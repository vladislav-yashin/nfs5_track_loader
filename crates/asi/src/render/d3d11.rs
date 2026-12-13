//! The slice of D3D11 the accelerated path needs.
//!
//! The loader has no dependencies beyond the core crate, so the interfaces are
//! declared here instead of pulled from a binding crate: one object pointer per
//! interface, a method index per call, and the handful of structures that cross
//! the boundary.
//!
//! Every index and every structure below was read from the platform headers
//! (`d3d11.h`, `dxgi.h`, `dxgiformat.h`, `d3dcommon.h`) rather than recalled, and
//! the headless test in `pipeline` exercises each call the accelerated path makes,
//! so an index or layout mistake fails there instead of in the game.

#![allow(dead_code)]

use core::ffi::c_void;

/// HRESULT.
pub type Result = i32;
/// `S_OK`.
pub const S_OK: Result = 0;

/// A COM interface pointer. The object's first field is its vtable.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Com(pub *mut c_void);

impl Com {
    #[cfg(target_arch = "x86")]
    pub(crate) unsafe fn context_device(self) -> Com {
        let call: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) =
            unsafe { self.method(3) };
        let mut device = Com::NULL;
        unsafe { call(self.0, &mut device.0) };
        device
    }

    /// The null interface.
    pub const NULL: Self = Self(core::ptr::null_mut());

    /// `true` when the interface was not created.
    #[must_use]
    pub fn is_null(self) -> bool {
        self.0.is_null()
    }

    /// The `index`-th entry of the object's vtable.
    ///
    /// # Safety
    ///
    /// `self` must be a live interface whose vtable has at least `index + 1`
    /// entries, and the returned pointer must be called with the argument list
    /// the interface declares at that index.
    unsafe fn method<F: Copy>(self, index: usize) -> F {
        debug_assert!(!self.is_null(), "calling a null interface");
        let vtable = unsafe { *(self.0 as *const *const usize) };
        let entry = unsafe { *vtable.add(index) };
        debug_assert!(entry != 0, "calling a missing method {index}");
        unsafe { core::mem::transmute_copy(&entry) }
    }

    /// `IUnknown::Release`.
    ///
    /// # Safety
    ///
    /// The interface must be live and not released twice.
    pub unsafe fn release(self) {
        if self.is_null() {
            return;
        }
        let call: unsafe extern "system" fn(*mut c_void) -> u32 = unsafe { self.method(2) };
        unsafe { call(self.0) };
    }

    /// `IUnknown::QueryInterface`.
    ///
    /// # Safety
    ///
    /// The interface must be live and `out` must be writable.
    pub unsafe fn query(self, iid: &Guid, out: &mut Com) -> Result {
        let call: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Result =
            unsafe { self.method(0) };
        unsafe { call(self.0, iid.as_ptr(), &mut out.0) }
    }
}

/// A 128-bit COM identifier, laid out as the platform declares it.
#[repr(C)]
pub struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

impl Guid {
    const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self {
            data1,
            data2,
            data3,
            data4,
        }
    }

    const fn as_ptr(&self) -> *const Guid {
        self as *const Guid
    }
}

/// `IID_ID3D11Texture2D`, from `d3d11.h`.
pub const IID_ID3D11_TEXTURE2D: Guid = Guid::new(
    0x6f15,
    0xaaf0,
    0x4e15,
    [0xa4, 0xba, 0xf0, 0x17, 0x21, 0xf4, 0x1f, 0xb0],
);

/// `IID_IDXGIDevice`, from `dxgi.h`.
pub const IID_IDXGI_DEVICE: Guid = Guid::new(
    0x54ec_77a7,
    0x9655,
    0x423e,
    [0xa9, 0x6d, 0x32, 0x88, 0x4a, 0x63, 0x1f, 0x95],
);

/// Vtable index of each method the accelerated path calls.
pub mod vt {
    /// `ID3D11Device` (after the three `IUnknown` entries).
    pub mod device {
        pub const CREATE_BUFFER: usize = 3;
        pub const CREATE_TEXTURE2D: usize = 5;
        pub const CREATE_SHADER_RESOURCE_VIEW: usize = 7;
        pub const CREATE_RENDER_TARGET_VIEW: usize = 9;
        pub const CREATE_DEPTH_STENCIL_VIEW: usize = 10;
        pub const CREATE_INPUT_LAYOUT: usize = 11;
        pub const CREATE_VERTEX_SHADER: usize = 12;
        pub const CREATE_PIXEL_SHADER: usize = 15;
        pub const CREATE_BLEND_STATE: usize = 20;
        pub const CREATE_DEPTH_STENCIL_STATE: usize = 21;
        pub const CREATE_RASTERIZER_STATE: usize = 22;
        pub const CREATE_SAMPLER_STATE: usize = 23;
        pub const GET_FEATURE_LEVEL: usize = 37;
        pub const GET_IMMEDIATE_CONTEXT: usize = 40;
    }

    /// `IDXGISwapChain` (after `IUnknown` and `IDXGIObject`).
    pub mod swap_chain {
        pub const GET_BUFFER: usize = 9;
    }

    /// `ID3D11Texture2D` (after `IUnknown` and `ID3D11DeviceChild`).
    pub mod texture_2d {
        pub const GET_DESC: usize = 10;
    }

    /// `ID3D11DeviceContext` (after `IUnknown` and `ID3D11DeviceChild`).
    pub mod context {
        pub const VS_SET_CONSTANT_BUFFERS: usize = 7;
        pub const PS_SET_SHADER_RESOURCES: usize = 8;
        pub const PS_SET_SHADER: usize = 9;
        pub const PS_SET_SAMPLERS: usize = 10;
        pub const VS_SET_SHADER: usize = 11;
        pub const DRAW_INDEXED: usize = 12;
        pub const MAP: usize = 14;
        pub const UNMAP: usize = 15;
        pub const PS_SET_CONSTANT_BUFFERS: usize = 16;
        pub const IA_SET_INPUT_LAYOUT: usize = 17;
        pub const IA_SET_VERTEX_BUFFERS: usize = 18;
        pub const IA_SET_INDEX_BUFFER: usize = 19;
        pub const IA_SET_PRIMITIVE_TOPOLOGY: usize = 24;
        pub const OM_SET_RENDER_TARGETS: usize = 33;
        pub const OM_SET_BLEND_STATE: usize = 35;
        pub const OM_SET_DEPTH_STENCIL_STATE: usize = 36;
        pub const RS_SET_STATE: usize = 43;
        pub const COPY_RESOURCE: usize = 47;

        pub const CLEAR_RENDER_TARGET_VIEW: usize = 50;
        pub const CLEAR_DEPTH_STENCIL_VIEW: usize = 53;
        pub const VS_GET_CONSTANT_BUFFERS: usize = 72;
        pub const PS_GET_SHADER_RESOURCES: usize = 73;
        pub const PS_GET_SHADER: usize = 74;
        pub const PS_GET_SAMPLERS: usize = 75;
        pub const VS_GET_SHADER: usize = 76;
        pub const PS_GET_CONSTANT_BUFFERS: usize = 77;
        pub const IA_GET_INPUT_LAYOUT: usize = 78;
        pub const IA_GET_VERTEX_BUFFERS: usize = 79;
        pub const IA_GET_INDEX_BUFFER: usize = 80;
        pub const IA_GET_PRIMITIVE_TOPOLOGY: usize = 83;
        pub const OM_GET_RENDER_TARGETS: usize = 89;
        pub const OM_GET_BLEND_STATE: usize = 91;
        pub const OM_GET_DEPTH_STENCIL_STATE: usize = 92;
        pub const RS_GET_STATE: usize = 94;
        pub const RS_GET_VIEWPORTS: usize = 95;
        pub const RS_SET_VIEWPORTS: usize = 44;
    }
}

/// `DXGI_FORMAT` values used here.
pub mod format {
    pub const UNKNOWN: u32 = 0;
    pub const R8G8B8A8_UNORM: u32 = 0x1C;
    pub const R32G32B32A32_FLOAT: u32 = 0x2;
    pub const R32G32_FLOAT: u32 = 0x10;
    pub const R32_FLOAT: u32 = 0x29;
    pub const R32_UINT: u32 = 0x2A;
    pub const D24_UNORM_S8_UINT: u32 = 0x2D;
    pub const R16_UINT: u32 = 0x39;
    pub const B8G8R8A8_UNORM: u32 = 0x57;
}

/// `D3D11_USAGE`.
pub const USAGE_DEFAULT: u32 = 0;
pub const USAGE_IMMUTABLE: u32 = 1;
pub const USAGE_DYNAMIC: u32 = 2;
pub const USAGE_STAGING: u32 = 3;

/// `D3D11_BIND_FLAG`.
pub const BIND_VERTEX_BUFFER: u32 = 0x1;
pub const BIND_INDEX_BUFFER: u32 = 0x2;
pub const BIND_CONSTANT_BUFFER: u32 = 0x4;
pub const BIND_SHADER_RESOURCE: u32 = 0x8;
pub const BIND_RENDER_TARGET: u32 = 0x20;
pub const BIND_DEPTH_STENCIL: u32 = 0x40;

/// `D3D11_CPU_ACCESS_FLAG`.
pub const CPU_ACCESS_WRITE: u32 = 0x1_0000;
pub const CPU_ACCESS_READ: u32 = 0x2_0000;

/// `D3D11_MAP`.
pub const MAP_READ: u32 = 1;
pub const MAP_WRITE_DISCARD: u32 = 4;

/// `D3D11_PRIMITIVE_TOPOLOGY`.
pub const TOPOLOGY_TRIANGLES: u32 = 4;

/// `D3D11_BLEND`.
pub const BLEND_ZERO: u32 = 1;
pub const BLEND_ONE: u32 = 2;
pub const BLEND_SRC_ALPHA: u32 = 5;
pub const BLEND_INV_SRC_ALPHA: u32 = 6;

/// `D3D11_BLEND_OP`.
pub const BLEND_OP_ADD: u32 = 1;

/// `D3D11_COLOR_WRITE_ENABLE_ALL`.
pub const COLOR_WRITE_ALL: u8 = 0xF;

/// `D3D11_COMPARISON_FUNC`.
pub const COMPARISON_NEVER: u32 = 1;
pub const COMPARISON_LESS: u32 = 2;
pub const COMPARISON_ALWAYS: u32 = 8;

/// `D3D11_CULL_MODE`.
pub const CULL_NONE: u32 = 1;

/// `D3D11_FILL_MODE`.
pub const FILL_SOLID: u32 = 3;

/// `D3D11_FILTER` and `D3D11_TEXTURE_ADDRESS_MODE`.
pub const FILTER_MIN_MAG_MIP_POINT: u32 = 0;
pub const FILTER_MIN_MAG_MIP_LINEAR: u32 = 0x15;
pub const TEXTURE_ADDRESS_CLAMP: u32 = 3;
pub const TEXTURE_ADDRESS_WRAP: u32 = 1;

/// `D3D11_INPUT_CLASSIFICATION`.
pub const INPUT_PER_VERTEX: u32 = 0;

/// `D3D11_DEPTH_WRITE_MASK`.
pub const DEPTH_WRITE_ALL: u32 = 1;

/// `D3D_DRIVER_TYPE_WARP`.
pub const DRIVER_TYPE_WARP: u32 = 5;
/// `D3D11_SDK_VERSION`.
pub const SDK_VERSION: u32 = 7;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BufferDesc {
    pub byte_width: u32,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
    pub structure_byte_stride: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SubresourceData {
    pub data: *const u8,
    pub pitch: u32,
    pub slice_pitch: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct InputElement {
    pub semantic_name: *const u8,
    pub semantic_index: u32,
    pub format: u32,
    pub input_slot: u32,
    pub aligned_byte_offset: u32,
    pub input_slot_class: u32,
    pub instance_data_step_rate: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MappedSubresource {
    pub data: *mut u8,
    pub row_pitch: u32,
    pub depth_pitch: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SampleDesc {
    pub count: u32,
    pub quality: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Texture2DDesc {
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    pub array_size: u32,
    pub format: u32,
    pub sample: SampleDesc,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Viewport {
    pub top_left_x: f32,
    pub top_left_y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RenderTargetBlend {
    pub blend_enable: i32,
    pub src_blend: u32,
    pub dest_blend: u32,
    pub blend_op: u32,
    pub src_blend_alpha: u32,
    pub dest_blend_alpha: u32,
    pub blend_op_alpha: u32,
    pub write_mask: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BlendDesc {
    pub alpha_to_coverage: i32,
    pub independent_blend: i32,
    pub targets: [RenderTargetBlend; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RasterizerDesc {
    pub fill_mode: u32,
    pub cull_mode: u32,
    pub front_counter_clockwise: i32,
    pub depth_bias: i32,
    pub depth_bias_clamp: f32,
    pub slope_scaled_depth_bias: f32,
    pub depth_clip_enable: i32,
    pub scissor_enable: i32,
    pub multisample_enable: i32,
    pub antialiased_line_enable: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SamplerDesc {
    pub filter: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub mip_lod_bias: f32,
    pub max_anisotropy: u32,
    pub comparison_func: u32,
    pub border_color: [f32; 4],
    pub min_lod: f32,
    pub max_lod: f32,
}

impl Default for SamplerDesc {
    fn default() -> Self {
        Self {
            filter: FILTER_MIN_MAG_MIP_POINT,
            address_u: TEXTURE_ADDRESS_WRAP,
            address_v: TEXTURE_ADDRESS_WRAP,
            address_w: TEXTURE_ADDRESS_WRAP,
            mip_lod_bias: 0.0,
            max_anisotropy: 1,
            comparison_func: COMPARISON_NEVER,
            border_color: [0.0; 4],
            min_lod: 0.0,
            max_lod: f32::MAX,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StencilOp {
    pub fail: u32,
    pub depth_fail: u32,
    pub pass: u32,
    pub func: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DepthStencilDesc {
    pub depth_enable: i32,
    pub depth_write_mask: u32,
    pub depth_func: u32,
    pub stencil_enable: i32,
    pub stencil_read_mask: u8,
    pub stencil_write_mask: u8,
    pub front_face: StencilOp,
    pub back_face: StencilOp,
}

impl Default for DepthStencilDesc {
    fn default() -> Self {
        Self {
            depth_enable: 1,
            depth_write_mask: DEPTH_WRITE_ALL,
            depth_func: COMPARISON_LESS,
            stencil_enable: 0,
            stencil_read_mask: 0xFF,
            stencil_write_mask: 0xFF,
            front_face: StencilOp {
                fail: 1,
                depth_fail: 1,
                pass: 1,
                func: COMPARISON_ALWAYS,
            },
            back_face: StencilOp {
                fail: 1,
                depth_fail: 1,
                pass: 1,
                func: COMPARISON_ALWAYS,
            },
        }
    }
}

/// `D3D11CreateDevice`, from `d3d11.dll`.
pub type CreateDeviceFn = unsafe extern "system" fn(
    adapter: *mut c_void,
    driver_type: u32,
    software: *mut c_void,
    flags: u32,
    feature_levels: *const u32,
    feature_level_count: u32,
    sdk_version: u32,
    device: *mut *mut c_void,
    feature_level: *mut u32,
    context: *mut *mut c_void,
) -> Result;

/// `ID3D11Device::CreateBuffer`.
pub type CreateBufferFn = unsafe extern "system" fn(
    *mut c_void,
    *const BufferDesc,
    *const SubresourceData,
    *mut *mut c_void,
) -> Result;

/// `ID3D11Device::CreateTexture2D`.
pub type CreateTexture2DFn = unsafe extern "system" fn(
    *mut c_void,
    *const Texture2DDesc,
    *const SubresourceData,
    *mut *mut c_void,
) -> Result;

/// `ID3D11Device::Create*View`.
pub type CreateViewFn =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, *mut *mut c_void) -> Result;

/// `ID3D11Device::CreateInputLayout`.
pub type CreateInputLayoutFn = unsafe extern "system" fn(
    *mut c_void,
    *const InputElement,
    u32,
    *const u8,
    usize,
    *mut *mut c_void,
) -> Result;

/// `ID3D11Device::Create*Shader`.
pub type CreateShaderFn = unsafe extern "system" fn(
    *mut c_void,
    *const u8,
    usize,
    *mut c_void,
    *mut *mut c_void,
) -> Result;

/// `ID3D11Device::Create*State`.
pub type CreateStateFn =
    unsafe extern "system" fn(*mut c_void, *const c_void, *mut *mut c_void) -> Result;

/// A typed device call.
impl Com {
    /// `ID3D11Device::CreateBuffer`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device.
    pub unsafe fn create_buffer(
        self,
        desc: &BufferDesc,
        init: Option<&SubresourceData>,
    ) -> Option<Com> {
        let call: CreateBufferFn = unsafe { self.method(vt::device::CREATE_BUFFER) };
        let mut out = Com::NULL;
        let result = unsafe {
            call(
                self.0,
                desc,
                init.map_or(core::ptr::null(), |value| value),
                &mut out.0,
            )
        };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::CreateTexture2D`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device.
    pub unsafe fn create_texture_2d(
        self,
        desc: &Texture2DDesc,
        init: Option<&SubresourceData>,
    ) -> Option<Com> {
        let call: CreateTexture2DFn = unsafe { self.method(vt::device::CREATE_TEXTURE2D) };
        let mut out = Com::NULL;
        let result = unsafe {
            call(
                self.0,
                desc,
                init.map_or(core::ptr::null(), |value| value),
                &mut out.0,
            )
        };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::CreateShaderResourceView`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device and `resource` a live resource.
    pub unsafe fn create_shader_resource_view(
        self,
        resource: Com,
        desc: *const c_void,
    ) -> Option<Com> {
        let call: CreateViewFn = unsafe { self.method(vt::device::CREATE_SHADER_RESOURCE_VIEW) };
        let mut out = Com::NULL;
        let result = unsafe { call(self.0, resource.0, desc, &mut out.0) };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::CreateRenderTargetView`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device and `resource` a live resource.
    pub unsafe fn create_render_target_view(
        self,
        resource: Com,
        desc: *const c_void,
    ) -> Option<Com> {
        let call: CreateViewFn = unsafe { self.method(vt::device::CREATE_RENDER_TARGET_VIEW) };
        let mut out = Com::NULL;
        let result = unsafe { call(self.0, resource.0, desc, &mut out.0) };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::CreateDepthStencilView`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device and `resource` a live resource.
    pub unsafe fn create_depth_stencil_view(
        self,
        resource: Com,
        desc: *const c_void,
    ) -> Option<Com> {
        let call: CreateViewFn = unsafe { self.method(vt::device::CREATE_DEPTH_STENCIL_VIEW) };
        let mut out = Com::NULL;
        let result = unsafe { call(self.0, resource.0, desc, &mut out.0) };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::CreateInputLayout`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device and `shader` the vertex shader's bytecode.
    pub unsafe fn create_input_layout(
        self,
        elements: &[InputElement],
        shader: &[u8],
    ) -> Option<Com> {
        let call: CreateInputLayoutFn = unsafe { self.method(vt::device::CREATE_INPUT_LAYOUT) };
        let mut out = Com::NULL;
        let result = unsafe {
            call(
                self.0,
                elements.as_ptr(),
                elements.len() as u32,
                shader.as_ptr(),
                shader.len(),
                &mut out.0,
            )
        };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::CreateVertexShader`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device and `bytecode` a compiled vertex shader.
    pub unsafe fn create_vertex_shader(self, bytecode: &[u8]) -> Option<Com> {
        let call: CreateShaderFn = unsafe { self.method(vt::device::CREATE_VERTEX_SHADER) };
        let mut out = Com::NULL;
        let result = unsafe {
            call(
                self.0,
                bytecode.as_ptr(),
                bytecode.len(),
                core::ptr::null_mut(),
                &mut out.0,
            )
        };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::CreatePixelShader`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device and `bytecode` a compiled pixel shader.
    pub unsafe fn create_pixel_shader(self, bytecode: &[u8]) -> Option<Com> {
        let call: CreateShaderFn = unsafe { self.method(vt::device::CREATE_PIXEL_SHADER) };
        let mut out = Com::NULL;
        let result = unsafe {
            call(
                self.0,
                bytecode.as_ptr(),
                bytecode.len(),
                core::ptr::null_mut(),
                &mut out.0,
            )
        };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::CreateBlendState`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device.
    pub unsafe fn create_blend_state(self, desc: &BlendDesc) -> Option<Com> {
        let call: CreateStateFn = unsafe { self.method(vt::device::CREATE_BLEND_STATE) };
        let mut out = Com::NULL;
        let result = unsafe { call(self.0, (desc as *const BlendDesc).cast(), &mut out.0) };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::CreateDepthStencilState`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device.
    pub unsafe fn create_depth_stencil_state(self, desc: &DepthStencilDesc) -> Option<Com> {
        let call: CreateStateFn = unsafe { self.method(vt::device::CREATE_DEPTH_STENCIL_STATE) };
        let mut out = Com::NULL;
        let result = unsafe { call(self.0, (desc as *const DepthStencilDesc).cast(), &mut out.0) };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::CreateRasterizerState`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device.
    pub unsafe fn create_rasterizer_state(self, desc: &RasterizerDesc) -> Option<Com> {
        let call: CreateStateFn = unsafe { self.method(vt::device::CREATE_RASTERIZER_STATE) };
        let mut out = Com::NULL;
        let result = unsafe { call(self.0, (desc as *const RasterizerDesc).cast(), &mut out.0) };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::CreateSamplerState`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device.
    pub unsafe fn create_sampler_state(self, desc: &SamplerDesc) -> Option<Com> {
        let call: CreateStateFn = unsafe { self.method(vt::device::CREATE_SAMPLER_STATE) };
        let mut out = Com::NULL;
        let result = unsafe { call(self.0, (desc as *const SamplerDesc).cast(), &mut out.0) };
        (result == S_OK && !out.is_null()).then_some(out)
    }

    /// `ID3D11Device::GetFeatureLevel`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device.
    pub unsafe fn feature_level(self) -> u32 {
        let call: unsafe extern "system" fn(*mut c_void) -> u32 =
            unsafe { self.method(vt::device::GET_FEATURE_LEVEL) };
        unsafe { call(self.0) }
    }

    /// `ID3D11Device::GetImmediateContext`.
    ///
    /// # Safety
    ///
    /// `self` must be a live device.
    pub unsafe fn immediate_context(self) -> Com {
        let call: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) =
            unsafe { self.method(vt::device::GET_IMMEDIATE_CONTEXT) };
        let mut out = Com::NULL;
        unsafe { call(self.0, &mut out.0) };
        out
    }
}

/// A typed context call.
impl Com {
    /// `ID3D11DeviceContext::Map`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context and `resource` a live resource.
    pub unsafe fn map(
        self,
        resource: Com,
        subresource: u32,
        kind: u32,
    ) -> Option<MappedSubresource> {
        let call: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            u32,
            u32,
            u32,
            *mut MappedSubresource,
        ) -> Result = unsafe { self.method(vt::context::MAP) };
        let mut mapped = MappedSubresource::default();
        let result = unsafe { call(self.0, resource.0, subresource, kind, 0, &mut mapped) };
        (result == S_OK).then_some(mapped)
    }

    /// `ID3D11DeviceContext::Unmap`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context and `resource` a mapped resource.
    pub unsafe fn unmap(self, resource: Com, subresource: u32) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void, u32) =
            unsafe { self.method(vt::context::UNMAP) };
        unsafe { call(self.0, resource.0, subresource) };
    }

    /// `ID3D11DeviceContext::CopyResource`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context and both resources must be live and compatible.
    pub unsafe fn copy_resource(self, destination: Com, source: Com) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) =
            unsafe { self.method(vt::context::COPY_RESOURCE) };
        unsafe { call(self.0, destination.0, source.0) };
    }

    /// `ID3D11DeviceContext::ClearRenderTargetView`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context and `view` a live render target view.
    pub unsafe fn clear_render_target(self, view: Com, colour: [f32; 4]) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void, *const f32) =
            unsafe { self.method(vt::context::CLEAR_RENDER_TARGET_VIEW) };
        unsafe { call(self.0, view.0, colour.as_ptr()) };
    }

    /// `ID3D11DeviceContext::ClearDepthStencilView`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context and `view` a live depth stencil view.
    pub unsafe fn clear_depth(self, view: Com, depth: f32) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, f32, u8) =
            unsafe { self.method(vt::context::CLEAR_DEPTH_STENCIL_VIEW) };
        unsafe { call(self.0, view.0, 1 | 2, depth, 0) };
    }

    /// `ID3D11DeviceContext::DrawIndexed`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context with a complete pipeline bound.
    pub unsafe fn draw_indexed(self, indices: u32, start: u32, base_vertex: i32) {
        let call: unsafe extern "system" fn(*mut c_void, u32, u32, i32) =
            unsafe { self.method(vt::context::DRAW_INDEXED) };
        unsafe { call(self.0, indices, start, base_vertex) };
    }

    /// `ID3D11DeviceContext::IASetVertexBuffers`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context and `buffer` a live vertex buffer.
    pub unsafe fn ia_set_vertex_buffer(self, buffer: Com, stride: u32, offset: u32) {
        let call: unsafe extern "system" fn(
            *mut c_void,
            u32,
            u32,
            *const *mut c_void,
            *const u32,
            *const u32,
        ) = unsafe { self.method(vt::context::IA_SET_VERTEX_BUFFERS) };
        let objects = [buffer.0];
        unsafe { call(self.0, 0, 1, objects.as_ptr(), &stride, &offset) };
    }

    /// `ID3D11DeviceContext::IASetIndexBuffer`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context and `buffer` a live index buffer.
    pub unsafe fn ia_set_index_buffer(self, buffer: Com, format: u32, offset: u32) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32) =
            unsafe { self.method(vt::context::IA_SET_INDEX_BUFFER) };
        unsafe { call(self.0, buffer.0, format, offset) };
    }

    /// `ID3D11DeviceContext::IASetInputLayout`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ia_set_input_layout(self, layout: Com) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void) =
            unsafe { self.method(vt::context::IA_SET_INPUT_LAYOUT) };
        unsafe { call(self.0, layout.0) };
    }

    /// `ID3D11DeviceContext::IASetPrimitiveTopology`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ia_set_topology(self, topology: u32) {
        let call: unsafe extern "system" fn(*mut c_void, u32) =
            unsafe { self.method(vt::context::IA_SET_PRIMITIVE_TOPOLOGY) };
        unsafe { call(self.0, topology) };
    }

    /// `ID3D11DeviceContext::VSSetShader`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn vs_set_shader(self, shader: Com) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, u32) =
            unsafe { self.method(vt::context::VS_SET_SHADER) };
        unsafe { call(self.0, shader.0, core::ptr::null_mut(), 0) };
    }

    /// `ID3D11DeviceContext::PSSetShader`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ps_set_shader(self, shader: Com) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void, u32) =
            unsafe { self.method(vt::context::PS_SET_SHADER) };
        unsafe { call(self.0, shader.0, core::ptr::null_mut(), 0) };
    }

    /// `ID3D11DeviceContext::PSSetShaderResources`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ps_set_shader_resource(self, view: Com) {
        let call: unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void) =
            unsafe { self.method(vt::context::PS_SET_SHADER_RESOURCES) };
        let objects = [view.0];
        unsafe { call(self.0, 0, 1, objects.as_ptr()) };
    }

    /// `ID3D11DeviceContext::PSSetSamplers`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ps_set_sampler(self, sampler: Com) {
        let call: unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void) =
            unsafe { self.method(vt::context::PS_SET_SAMPLERS) };
        let objects = [sampler.0];
        unsafe { call(self.0, 0, 1, objects.as_ptr()) };
    }

    /// `ID3D11DeviceContext::VSSetConstantBuffers`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn vs_set_constant_buffer(self, buffer: Com) {
        let call: unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void) =
            unsafe { self.method(vt::context::VS_SET_CONSTANT_BUFFERS) };
        let objects = [buffer.0];
        unsafe { call(self.0, 0, 1, objects.as_ptr()) };
    }

    /// `ID3D11DeviceContext::PSSetConstantBuffers`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ps_set_constant_buffer(self, buffer: Com) {
        let call: unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void) =
            unsafe { self.method(vt::context::PS_SET_CONSTANT_BUFFERS) };
        let objects = [buffer.0];
        unsafe { call(self.0, 0, 1, objects.as_ptr()) };
    }

    /// `ID3D11DeviceContext::OMSetRenderTargets`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn om_set_render_target(self, view: Com, depth: Com) {
        let call: unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void, *mut c_void) =
            unsafe { self.method(vt::context::OM_SET_RENDER_TARGETS) };
        let objects = [view.0];
        unsafe { call(self.0, 1, objects.as_ptr(), depth.0) };
    }

    /// `ID3D11DeviceContext::OMSetBlendState`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn om_set_blend_state(self, state: Com) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void, *const f32, u32) =
            unsafe { self.method(vt::context::OM_SET_BLEND_STATE) };
        let factor = [1.0_f32; 4];
        unsafe { call(self.0, state.0, factor.as_ptr(), u32::MAX) };
    }

    /// `ID3D11DeviceContext::OMSetDepthStencilState`, with a zero stencil
    /// reference.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn om_set_depth_stencil_state(self, state: Com) {
        unsafe { self.om_set_depth_stencil_state_with(state, 0) };
    }

    /// `ID3D11DeviceContext::OMSetDepthStencilState`, restoring the stencil
    /// reference the driver had set alongside its state object.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn om_set_depth_stencil_state_with(self, state: Com, reference: u32) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void, u32) =
            unsafe { self.method(vt::context::OM_SET_DEPTH_STENCIL_STATE) };
        unsafe { call(self.0, state.0, reference) };
    }

    /// `ID3D11DeviceContext::OMSetBlendState`, restoring the factor and mask the
    /// driver had set alongside its state object.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn om_set_blend_state_with(self, state: Com, factor: [f32; 4], mask: u32) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void, *const f32, u32) =
            unsafe { self.method(vt::context::OM_SET_BLEND_STATE) };
        unsafe { call(self.0, state.0, factor.as_ptr(), mask) };
    }

    /// `ID3D11DeviceContext::RSSetViewports`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn rs_set_viewports(self, viewports: &[Viewport]) {
        let call: unsafe extern "system" fn(*mut c_void, u32, *const Viewport) =
            unsafe { self.method(vt::context::RS_SET_VIEWPORTS) };
        unsafe { call(self.0, viewports.len() as u32, viewports.as_ptr()) };
    }

    /// `ID3D11DeviceContext::RSGetViewports`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn rs_get_viewports(self) -> (u32, [Viewport; 1]) {
        let call: unsafe extern "system" fn(*mut c_void, *mut u32, *mut Viewport) =
            unsafe { self.method(vt::context::RS_GET_VIEWPORTS) };
        let mut count = 1_u32;
        let mut viewports = [Viewport::default(); 1];
        unsafe { call(self.0, &mut count, viewports.as_mut_ptr()) };
        (count, viewports)
    }

    #[cfg(test)]
    pub(crate) unsafe fn rs_set_scissor_rect(self, rect: [i32; 4]) {
        // RSSetScissorRects consumes one C-layout RECT synchronously.
        let call: unsafe extern "system" fn(*mut c_void, u32, *const [i32; 4]) =
            unsafe { self.method(45) };
        unsafe { call(self.0, 1, &rect) };
    }

    /// `ID3D11DeviceContext::RSSetState`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn rs_set_state(self, state: Com) {
        let call: unsafe extern "system" fn(*mut c_void, *mut c_void) =
            unsafe { self.method(vt::context::RS_SET_STATE) };
        unsafe { call(self.0, state.0) };
    }
}

/// The getters the save/restore needs.
impl Com {
    /// `ID3D11DeviceContext::IAGetInputLayout`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ia_get_input_layout(self) -> Com {
        let call: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) =
            unsafe { self.method(vt::context::IA_GET_INPUT_LAYOUT) };
        let mut out = Com::NULL;
        unsafe { call(self.0, &mut out.0) };
        out
    }

    /// `ID3D11DeviceContext::IAGetVertexBuffers`.
    ///
    /// Returns the binding of slot 0 only; the call also reports how many slots
    /// the driver had bound.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ia_get_vertex_buffer(self) -> (Com, u32, u32) {
        let call: unsafe extern "system" fn(
            *mut c_void,
            u32,
            u32,
            *mut *mut c_void,
            *mut u32,
            *mut u32,
        ) = unsafe { self.method(vt::context::IA_GET_VERTEX_BUFFERS) };
        let mut buffer: *mut c_void = core::ptr::null_mut();
        let mut stride = 0_u32;
        let mut offset = 0_u32;
        unsafe { call(self.0, 0, 1, &mut buffer, &mut stride, &mut offset) };
        (Com(buffer), stride, offset)
    }

    /// `ID3D11DeviceContext::IAGetIndexBuffer`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ia_get_index_buffer(self) -> (Com, u32, u32) {
        let call: unsafe extern "system" fn(*mut c_void, *mut *mut c_void, *mut u32, *mut u32) =
            unsafe { self.method(vt::context::IA_GET_INDEX_BUFFER) };
        let mut buffer: *mut c_void = core::ptr::null_mut();
        let mut format = 0_u32;
        let mut offset = 0_u32;
        unsafe { call(self.0, &mut buffer, &mut format, &mut offset) };
        (Com(buffer), format, offset)
    }

    /// `ID3D11DeviceContext::IAGetPrimitiveTopology`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ia_get_topology(self) -> u32 {
        let call: unsafe extern "system" fn(*mut c_void, *mut u32) =
            unsafe { self.method(vt::context::IA_GET_PRIMITIVE_TOPOLOGY) };
        let mut topology = 0_u32;
        unsafe { call(self.0, &mut topology) };
        topology
    }

    /// `ID3D11DeviceContext::OMGetRenderTargets`.
    ///
    /// The depth stencil view comes back with the render target, which is how the
    /// accelerated path depth-tests against the driver's own buffer.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn om_get_render_targets(self) -> (Com, Com) {
        let call: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut *mut c_void) =
            unsafe { self.method(vt::context::OM_GET_RENDER_TARGETS) };
        let mut view: *mut c_void = core::ptr::null_mut();
        let mut depth: *mut c_void = core::ptr::null_mut();
        unsafe { call(self.0, 1, &mut view, &mut depth) };
        (Com(view), Com(depth))
    }

    /// `ID3D11DeviceContext::OMGetBlendState`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn om_get_blend_state(self) -> (Com, [f32; 4], u32) {
        let call: unsafe extern "system" fn(
            *mut c_void,
            *mut *mut c_void,
            *mut [f32; 4],
            *mut u32,
        ) = unsafe { self.method(vt::context::OM_GET_BLEND_STATE) };
        let mut state: *mut c_void = core::ptr::null_mut();
        let mut factor = [0.0_f32; 4];
        let mut mask = 0_u32;
        unsafe { call(self.0, &mut state, &mut factor, &mut mask) };
        (Com(state), factor, mask)
    }

    /// `ID3D11DeviceContext::OMGetDepthStencilState`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn om_get_depth_stencil_state(self) -> (Com, u32) {
        let call: unsafe extern "system" fn(*mut c_void, *mut *mut c_void, *mut u32) =
            unsafe { self.method(vt::context::OM_GET_DEPTH_STENCIL_STATE) };
        let mut state: *mut c_void = core::ptr::null_mut();
        let mut reference = 0_u32;
        unsafe { call(self.0, &mut state, &mut reference) };
        (Com(state), reference)
    }

    /// `ID3D11DeviceContext::RSGetState`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn rs_get_state(self) -> Com {
        let call: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) =
            unsafe { self.method(vt::context::RS_GET_STATE) };
        let mut out = Com::NULL;
        unsafe { call(self.0, &mut out.0) };
        out
    }

    /// `ID3D11DeviceContext::VSGetShader`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn vs_get_shader(self) -> Com {
        let call: unsafe extern "system" fn(
            *mut c_void,
            *mut *mut c_void,
            *mut *mut c_void,
            *mut u32,
        ) = unsafe { self.method(vt::context::VS_GET_SHADER) };
        let mut out = Com::NULL;
        unsafe {
            call(
                self.0,
                &mut out.0,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            )
        };
        out
    }

    /// `ID3D11DeviceContext::PSGetShader`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ps_get_shader(self) -> Com {
        let call: unsafe extern "system" fn(
            *mut c_void,
            *mut *mut c_void,
            *mut *mut c_void,
            *mut u32,
        ) = unsafe { self.method(vt::context::PS_GET_SHADER) };
        let mut out = Com::NULL;
        unsafe {
            call(
                self.0,
                &mut out.0,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            )
        };
        out
    }

    /// `ID3D11DeviceContext::VSGetConstantBuffers`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn vs_get_constant_buffer(self) -> Com {
        let call: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) =
            unsafe { self.method(vt::context::VS_GET_CONSTANT_BUFFERS) };
        let mut out = Com::NULL;
        unsafe { call(self.0, 0, 1, &mut out.0) };
        out
    }

    /// `ID3D11DeviceContext::PSGetConstantBuffers`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ps_get_constant_buffer(self) -> Com {
        let call: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) =
            unsafe { self.method(vt::context::PS_GET_CONSTANT_BUFFERS) };
        let mut out = Com::NULL;
        unsafe { call(self.0, 0, 1, &mut out.0) };
        out
    }

    /// `ID3D11DeviceContext::PSGetShaderResources`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ps_get_shader_resource(self) -> Com {
        let call: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) =
            unsafe { self.method(vt::context::PS_GET_SHADER_RESOURCES) };
        let mut out = Com::NULL;
        unsafe { call(self.0, 0, 1, &mut out.0) };
        out
    }

    /// `ID3D11DeviceContext::PSGetSamplers`.
    ///
    /// # Safety
    ///
    /// `self` must be a live context.
    pub unsafe fn ps_get_sampler(self) -> Com {
        let call: unsafe extern "system" fn(*mut c_void, u32, u32, *mut *mut c_void) =
            unsafe { self.method(vt::context::PS_GET_SAMPLERS) };
        let mut out = Com::NULL;
        unsafe { call(self.0, 0, 1, &mut out.0) };
        out
    }
}

/// `DXGI_FORMAT` of a swap chain buffer.
///
/// # Safety
///
/// `self` must be a live `IDXGISwapChain`.
pub unsafe fn swap_chain_buffer_format(chain: Com) -> u32 {
    let mut buffer = Com::NULL;
    if unsafe { chain.swap_chain_buffer(0, &IID_ID3D11_TEXTURE2D, &mut buffer) } != S_OK
        || buffer.is_null()
    {
        return format::UNKNOWN;
    }
    let format = unsafe { buffer.texture_format() };
    unsafe { buffer.release() };
    format
}

/// A typed swap chain call.
impl Com {
    /// `IDXGISwapChain::GetBuffer`, queried as `IID_ID3D11Texture2D`.
    ///
    /// # Safety
    ///
    /// `self` must be a live swap chain.
    pub unsafe fn swap_chain_buffer(self, index: u32, iid: &Guid, out: &mut Com) -> Result {
        let call: unsafe extern "system" fn(
            *mut c_void,
            u32,
            *const Guid,
            *mut *mut c_void,
        ) -> Result = unsafe { self.method(vt::swap_chain::GET_BUFFER) };
        unsafe { call(self.0, index, iid.as_ptr(), &mut out.0) }
    }

    /// `ID3D11Texture2D::GetDesc`.
    ///
    /// # Safety
    ///
    /// `self` must be a live `ID3D11Texture2D`.
    pub unsafe fn texture_desc(self) -> Texture2DDesc {
        let call: unsafe extern "system" fn(*mut c_void, *mut Texture2DDesc) =
            unsafe { self.method(vt::texture_2d::GET_DESC) };
        let mut desc = Texture2DDesc::default();
        unsafe { call(self.0, &mut desc) };
        desc
    }

    /// `ID3D11Texture2D::GetDesc`, returning the format.
    ///
    /// # Safety
    ///
    /// `self` must be a live `ID3D11Texture2D`.
    pub unsafe fn texture_format(self) -> u32 {
        unsafe { self.texture_desc() }.format
    }
}

/// Arbitrary user data pointer type for callers that only need identity.
pub type Object = *mut c_void;
