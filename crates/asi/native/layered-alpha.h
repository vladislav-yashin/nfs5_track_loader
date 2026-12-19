#pragma once

#include <d3d11.h>
#include <d3dcompiler.h>
#include <wrl/client.h>
#include <cstdint>
#include <cstdio>
#include <utility>

namespace external {
namespace layered {
using Microsoft::WRL::ComPtr;

// FullAmbient packages carry both cutouts and real translucency. A filtered
// fence need not have a single zero-alpha sample at a distance. Preserve depth
// for solid texels, then combine the partial samples *without* writing Z.
// Weights approximate colour ordering; transmission is multiplicative.
constexpr char shader[] = R"(
Texture2D tile : register(t0);
SamplerState filtering : register(s0);
struct Pixel { float4 position : SV_Position; float2 uv : TEXCOORD0; };

float4 solid(Pixel input) : SV_Target {
    float4 color = tile.Sample(filtering, input.uv);
    if (color.a < 1.0) discard;
    return color;
}

struct Layers { float4 sum : SV_Target0; float opacity : SV_Target1; };
Layers partial(Pixel input, bool cutout) {
    float4 color = tile.Sample(filtering, input.uv);
    // Keep the original material tests; the solid pass owns alpha == 1.
    if (color.a >= 1.0 || (cutout ? color.a <= 10.0/255.0 : color.a < 0.5/255.0)) discard;
    // SV_Position.w is reciprocal view depth. Keep weights positive even
    // for distant foliage and bounded near the camera on a half-float RT.
    float nearWeight = saturate(8.0 * input.position.w);
    float weight = color.a * (0.0625 + nearWeight * nearWeight);
    Layers result;
    result.sum = float4(color.rgb * weight, weight);
    result.opacity = color.a;
    return result;
}
Layers regularLayer(Pixel input) { return partial(input, false); }
Layers cutoutLayer(Pixel input) { return partial(input, true); }

float4 fullscreen(uint id : SV_VertexID) : SV_Position {
    return float4(id == 1 ? 3 : -1, id == 2 ? 3 : -1, 0, 1);
}
float4 combine(float4 sum, float transmission) {
    if (sum.a <= 0.0) discard;
    return float4(sum.rgb / sum.a, 1.0 - transmission);
}
Texture2D<float4> sums : register(t1);
Texture2D<float> transmission : register(t2);
float4 composite(float4 p : SV_Position) : SV_Target {
    int3 at = int3(p.xy, 0);
    return combine(sums.Load(at), transmission.Load(at));
}
Texture2DMS<float4> sumsMS : register(t3);
Texture2DMS<float> transmissionMS : register(t4);
float4 compositeMS(float4 p : SV_Position, uint sampleIdx : SV_SampleIndex) : SV_Target {
    return combine(sumsMS.Load(int2(p.xy), sampleIdx), transmissionMS.Load(int2(p.xy), sampleIdx));
}
)";

struct Plane {
    ComPtr<ID3D11RenderTargetView> target;
    ComPtr<ID3D11ShaderResourceView> samples;

    bool Create(ID3D11Device* device, unsigned w, unsigned h, DXGI_SAMPLE_DESC aa, DXGI_FORMAT fmt) {
        const D3D11_TEXTURE2D_DESC desc{w,h,1,1,fmt,aa,D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET|D3D11_BIND_SHADER_RESOURCE,0,0};
        ComPtr<ID3D11Texture2D> texture;
        return SUCCEEDED(device->CreateTexture2D(&desc,nullptr,texture.GetAddressOf())) &&
            SUCCEEDED(device->CreateRenderTargetView(texture.Get(),nullptr,target.GetAddressOf())) &&
            SUCCEEDED(device->CreateShaderResourceView(texture.Get(),nullptr,samples.GetAddressOf()));
    }
};

// Include the first draw in the failure boundary: sample format support and
// allocation must be known before even the opaque part reaches the game RT.
inline bool Supported(ID3D11Device* device, unsigned w, unsigned h, DXGI_SAMPLE_DESC aa) {
    constexpr std::uint64_t budget=320ull*1024*1024;
    if (!w || !h || w>16384 || h>16384 || !aa.Count || aa.Count>32 ||
        (aa.Count & (aa.Count-1)) || std::uint64_t(w)*h*aa.Count*9>budget) return false;
    const unsigned required=D3D11_FORMAT_SUPPORT_RENDER_TARGET|D3D11_FORMAT_SUPPORT_BLENDABLE|
        D3D11_FORMAT_SUPPORT_SHADER_LOAD|(aa.Count==1 ? 0u :
        D3D11_FORMAT_SUPPORT_MULTISAMPLE_RENDERTARGET|D3D11_FORMAT_SUPPORT_MULTISAMPLE_LOAD);
    for (const auto format : {DXGI_FORMAT_R16G16B16A16_FLOAT,DXGI_FORMAT_R8_UNORM}) {
        unsigned support{}, levels{};
        if (FAILED(device->CheckFormatSupport(format,&support)) || (support&required)!=required ||
            FAILED(device->CheckMultisampleQualityLevels(format,aa.Count,&levels)) || !levels ||
            (aa.Quality>=levels && aa.Quality!=D3D11_STANDARD_MULTISAMPLE_PATTERN &&
             aa.Quality!=D3D11_CENTER_MULTISAMPLE_PATTERN)) return false;
    }
    return true;
}

struct Surfaces {
    unsigned width{}, height{};
    DXGI_SAMPLE_DESC aa{};
    Plane sum, transmission;

    bool Prepare(ID3D11Device* device, ID3D11RenderTargetView* target, unsigned w, unsigned h) {
        ComPtr<ID3D11Resource> resource;
        ComPtr<ID3D11Texture2D> texture;
        D3D11_TEXTURE2D_DESC desc{};
        target->GetResource(resource.GetAddressOf());
        if (!resource || FAILED(resource.As(&texture))) return false;
        texture->GetDesc(&desc);
        const auto samples=desc.SampleDesc;
        if (!w || !h || w!=desc.Width || h!=desc.Height || desc.ArraySize!=1 || desc.MipLevels!=1 ||
            !samples.Count || samples.Count>32) return false;
        if (width==w && height==h && samples.Count==aa.Count && samples.Quality==aa.Quality) return true;
        // A single, reusable main/mirror pair. Never retain the old set on a
        // resize, and fail before touching the destination if either RT fails.
        *this={};
        if (!Supported(device,w,h,samples)) return false;
        Surfaces next{w,h,samples,{},{}};
        if (!next.sum.Create(device,w,h,samples,DXGI_FORMAT_R16G16B16A16_FLOAT) ||
            !next.transmission.Create(device,w,h,samples,DXGI_FORMAT_R8_UNORM)) return false;
        *this=std::move(next);
        return true;
    }
};

struct Pass {
    ComPtr<ID3D11VertexShader> fullscreen;
    ComPtr<ID3D11PixelShader> solid, regular, cutout, composite, compositeMS;
    ComPtr<ID3D11DepthStencilState> readOnly;
    ComPtr<ID3D11BlendState> accumulate;
    Surfaces surfaces;

    bool Create(ID3D11Device* device, D3D11_DEPTH_STENCIL_DESC depth) {
        if (device->GetFeatureLevel()<D3D_FEATURE_LEVEL_10_1) return false;
        ComPtr<ID3DBlob> code;
        auto compile=[&](const char* entry,const char* profile) {
            ComPtr<ID3DBlob> errors;
            const auto result=D3DCompile(shader,sizeof shader,nullptr,nullptr,nullptr,entry,profile,
                D3DCOMPILE_ENABLE_STRICTNESS|D3DCOMPILE_OPTIMIZATION_LEVEL3,0,
                code.ReleaseAndGetAddressOf(),errors.GetAddressOf());
            if (FAILED(result) && errors) std::fputs(static_cast<const char*>(errors->GetBufferPointer()),stderr);
            return SUCCEEDED(result);
        };
        auto pixel=[&](const char* entry,ComPtr<ID3D11PixelShader>& out) {
            return compile(entry,"ps_4_1") && SUCCEEDED(device->CreatePixelShader(code->GetBufferPointer(),
                code->GetBufferSize(),nullptr,out.GetAddressOf()));
        };
        if (!compile("fullscreen","vs_4_1") || FAILED(device->CreateVertexShader(code->GetBufferPointer(),
            code->GetBufferSize(),nullptr,fullscreen.GetAddressOf())) || !pixel("solid",solid) ||
            !pixel("cutoutLayer",cutout) || !pixel("regularLayer",regular) ||
            !pixel("composite",composite) || !pixel("compositeMS",compositeMS)) return false;
        depth.DepthWriteMask=D3D11_DEPTH_WRITE_MASK_ZERO;
        D3D11_BLEND_DESC blend{};
        blend.IndependentBlendEnable=TRUE;
        blend.RenderTarget[0]={TRUE,D3D11_BLEND_ONE,D3D11_BLEND_ONE,D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ONE,D3D11_BLEND_ONE,D3D11_BLEND_OP_ADD,D3D11_COLOR_WRITE_ENABLE_ALL};
        blend.RenderTarget[1]={TRUE,D3D11_BLEND_ZERO,D3D11_BLEND_INV_SRC_COLOR,D3D11_BLEND_OP_ADD,
            D3D11_BLEND_ZERO,D3D11_BLEND_ONE,D3D11_BLEND_OP_ADD,D3D11_COLOR_WRITE_ENABLE_RED};
        return SUCCEEDED(device->CreateDepthStencilState(&depth,readOnly.GetAddressOf())) &&
            SUCCEEDED(device->CreateBlendState(&blend,accumulate.GetAddressOf()));
    }

    void Begin(ID3D11DeviceContext* ctx, ID3D11DepthStencilView* depth) const {
        constexpr float zero[4]{}, one[4]{1,1,1,1};
        ID3D11RenderTargetView* targets[]{surfaces.sum.target.Get(),surfaces.transmission.target.Get()};
        ctx->ClearRenderTargetView(targets[0],zero);
        ctx->ClearRenderTargetView(targets[1],one);
        ctx->OMSetRenderTargets(2,targets,depth);
        ctx->OMSetDepthStencilState(readOnly.Get(),0);
        ctx->OMSetBlendState(accumulate.Get(),nullptr,~0u);
    }

    void Resolve(ID3D11DeviceContext* ctx, ID3D11RenderTargetView* target, ID3D11BlendState* blend,
                 ID3D11RasterizerState* noCull) const {
        const bool msaa=surfaces.aa.Count>1;
        ID3D11ShaderResourceView* sources[]{surfaces.sum.samples.Get(),surfaces.transmission.samples.Get()};
        ctx->OMSetRenderTargets(1,&target,nullptr);
        ctx->OMSetBlendState(blend,nullptr,~0u);
        ctx->RSSetState(noCull); // same scissor, including a partial mirror
        ctx->IASetInputLayout(nullptr);
        ctx->VSSetShader(fullscreen.Get(),nullptr,0);
        ctx->PSSetShader(msaa?compositeMS.Get():composite.Get(),nullptr,0);
        ctx->PSSetShaderResources(msaa?3:1,2,sources);
        ctx->Draw(3,0);
        ID3D11ShaderResourceView* clear[2]{};
        ctx->PSSetShaderResources(msaa?3:1,2,clear);
    }
};
}
}
