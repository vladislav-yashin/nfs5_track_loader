#include "d3d11-package.h"
#include "frame-diagnostics.h"
#include "layered-alpha.h"
#include <d3dcompiler.h>
#include <dxgi1_4.h>
#include <bit>
#include <filesystem>
#include <fstream>
#include <unordered_map>
#include <wrl/client.h>

namespace external {
using Microsoft::WRL::ComPtr;
namespace {
constexpr char shader[] = R"(
cbuffer Projection : register(b0) {
    float4 eyeX, eyeY, eyeZ;
    float4 mapping;
    float4 viewport;
};
Texture2D tile : register(t0);
SamplerState filtering : register(s0);
struct ToPixel { float4 position : SV_Position; float2 uv : TEXCOORD0;
#ifdef BAKED_DIFFUSE
    float3 diffuse : COLOR0;
#endif
};
ToPixel vs(float3 worldPosition : POSITION, float2 uv : TEXCOORD0
#ifdef BAKED_DIFFUSE
    , float4 diffuse : COLOR0
#endif
) {
    float4 local = float4(worldPosition, 1);
    float x = dot(eyeX, local), y = dot(eyeY, local), z = dot(eyeZ, local);
    ToPixel result;
    result.position = float4(x * mapping.x + z * viewport.x,
        y * mapping.y + z * viewport.y, z * mapping.z + mapping.w, z);
    result.uv = uv;
#ifdef BAKED_DIFFUSE
    result.diffuse = diffuse.rgb;
#endif
    return result;
}
float4 ps(ToPixel input) : SV_Target {
    float4 color = tile.Sample(filtering, input.uv);
    clip(color.a - (0.5 / 255.0));
#ifdef BAKED_DIFFUSE
    color.rgb *= input.diffuse;
#endif
    return color;
}
float4 psCutout(ToPixel input) : SV_Target {
    float4 color = tile.Sample(filtering, input.uv);
    // Thrash alpha test: GREATER 10. Transparent texels must not write depth.
    if (color.a <= (10.0 / 255.0)) discard;
    return color;
}
)";

struct PackageVertex { dx11z::WorldAtlasVertex base; std::uint32_t rgba; };
static_assert(sizeof(PackageVertex)==24);

struct Texture {
    ComPtr<ID3D11ShaderResourceView> tile;
    bool opaque{};
};
struct Mesh {
    ComPtr<ID3D11Buffer> vertices, indices;
    Texture texture;
    ComPtr<ID3D11SamplerState> sampler;
    bool cutout{}, reciprocal{};
    std::vector<std::uint16_t> order;
    std::vector<AtlasRange> ranges;
    std::vector<unsigned> selected;
    unsigned first{}, count{};
};
// Only proof within each independently selectable descriptor permits
// suppressing one of the opposite windings. Packed indices include UV.
bool ReciprocalPairs(const AtlasMaterial& group) {
    for (const auto& range : group.ranges) {
        if (range.count%6 || range.first>group.indices.size() ||
            range.count>group.indices.size()-range.first) return false;
        for (unsigned i=range.first;i<range.first+range.count;i+=6) {
            const auto* p=group.indices.data()+i;
            if (p[0]!=p[3] || p[1]!=p[5] || p[2]!=p[4]) return false;
        }
    }
    return !group.ranges.empty();
}

template<class T> T Load(const unsigned char* bytes) {
    T value;
    std::memcpy(&value,bytes,sizeof value);
    return value;
}

bool Immutable(ID3D11Device* device, unsigned binding, const void* bytes, unsigned size,
               ID3D11Buffer** out) {
    const D3D11_BUFFER_DESC desc{size,D3D11_USAGE_IMMUTABLE,binding,0,0,0};
    const D3D11_SUBRESOURCE_DATA data{bytes,0,0};
    return SUCCEEDED(device->CreateBuffer(&desc,&data,out));
}

struct TextureArchive {
    struct Entry { unsigned begin, end; };
    std::ifstream input;
    std::unordered_map<unsigned,Entry> offsets;

    bool Open(const wchar_t* path) {
        input.open(std::filesystem::path(path),std::ios::binary|std::ios::ate);
        const std::streamoff length=input.tellg();
        if (length<16 || length>1024ll*1024*1024) return false;
        const auto size=static_cast<unsigned>(length);
        std::array<unsigned char,16> archiveHeader{};
        if (!input.seekg(0).read(reinterpret_cast<char*>(archiveHeader.data()),archiveHeader.size()) ||
            std::memcmp(archiveHeader.data(),"SHPI",4) ||
            Load<unsigned>(archiveHeader.data()+4)!=size) return false;
        const unsigned count=Load<unsigned>(archiveHeader.data()+8);
        if (!count || count>8192 || 16+8*count>size) return false;
        std::vector<unsigned char> table(8*count);
        if (!input.read(reinterpret_cast<char*>(table.data()),table.size())) return false;
        std::vector<std::pair<unsigned,unsigned>> entries;
        entries.reserve(count);
        for (unsigned i=0;i<count;++i) {
            const auto* entry=table.data()+8*i;
            const auto start=Load<unsigned>(entry+4);
            if (start<16+8*count || start>size-16) return false;
            entries.emplace_back(start,Load<unsigned>(entry));
        }
        std::sort(entries.begin(),entries.end());
        offsets.reserve(count);
        for (unsigned i=0;i<count;++i) {
            const auto [start,id]=entries[i];
            const auto end = i+1<count ? entries[i+1].first : size;
            if (end-start<16 || !offsets.try_emplace(id,Entry{start,end}).second) return false;
        }
        return true;
    }

    bool Upload(ID3D11Device* device, unsigned id, Texture& result, std::uint64_t& residentBytes) {
        const auto entry=offsets.find(id);
        if (entry==offsets.end()) return false;
        std::array<unsigned char,16> header{};
        if (!input.seekg(entry->second.begin).read(reinterpret_cast<char*>(header.data()),header.size()) ||
            header[0]!=0x7d) return false;
        const unsigned w=Load<std::uint16_t>(header.data()+4), h=Load<std::uint16_t>(header.data()+6);
        const unsigned levels=1+(Load<std::uint16_t>(header.data()+14)>>12);
        if (!w || !h || w>4096 || h>4096 || levels>std::bit_width(std::max(w,h))) return false;
        std::array<unsigned,13> offsets{};
        unsigned payloadBytes=0;
        for (unsigned level=0;level<levels;++level) {
            offsets[level]=payloadBytes;
            payloadBytes+=4*std::max(1u,w>>level)*std::max(1u,h>>level);
        }
        constexpr std::uint64_t residentBudget=384ull*1024*1024;
        if (payloadBytes>entry->second.end-entry->second.begin-header.size() ||
            residentBytes+payloadBytes>residentBudget) return false;
        std::vector<unsigned char> bytes(payloadBytes);
        if (!input.read(reinterpret_cast<char*>(bytes.data()),bytes.size())) return false;
        std::array<D3D11_SUBRESOURCE_DATA,13> levelsData{};
        bool opaque=true;
        for (unsigned level=0;level<levels;++level) {
            const unsigned lw=std::max(1u,w>>level), lh=std::max(1u,h>>level), pitch=4*lw;
            const auto* pixels=bytes.data()+offsets[level];
            levelsData[level]={pixels,pitch,pitch*lh};
            for (unsigned i=3;i<pitch*lh && opaque;i+=4) opaque=pixels[i]==255;
        }
        const D3D11_TEXTURE2D_DESC desc{w,h,levels,1,DXGI_FORMAT_B8G8R8A8_UNORM,{1,0},
            D3D11_USAGE_IMMUTABLE,D3D11_BIND_SHADER_RESOURCE,0,0};
        ComPtr<ID3D11Texture2D> texture;
        result.opaque=opaque;
        if (FAILED(device->CreateTexture2D(&desc,levelsData.data(),texture.GetAddressOf())) ||
            FAILED(device->CreateShaderResourceView(texture.Get(),nullptr,result.tile.GetAddressOf()))) return false;
        residentBytes+=payloadBytes;
        return true;
    }
};

struct Projection {
    float eye[3][4], mapping[4], viewport[4];
};

struct Timestamp {
    ComPtr<ID3D11Query> disjoint, start, end;
    std::int64_t issued{};
    unsigned cadence{};
    unsigned completed{};

    void Create(ID3D11Device* device) {
        D3D11_QUERY_DESC desc{D3D11_QUERY_TIMESTAMP_DISJOINT,0};
        if (FAILED(device->CreateQuery(&desc,disjoint.GetAddressOf()))) return;
        desc.Query=D3D11_QUERY_TIMESTAMP;
        if (FAILED(device->CreateQuery(&desc,start.GetAddressOf())) ||
            FAILED(device->CreateQuery(&desc,end.GetAddressOf()))) disjoint.Reset();
    }

    bool Begin(ID3D11DeviceContext* ctx, IDXGIAdapter3* adapter, bool mirror) {
        if (!disjoint) return false;
        if (issued) {
            constexpr auto flags=D3D11_ASYNC_GETDATA_DONOTFLUSH;
            D3D11_QUERY_DATA_TIMESTAMP_DISJOINT clock{};
            UINT64 a=0,b=0;
            const auto ready=ctx->GetData(disjoint.Get(),&clock,sizeof clock,flags);
            if (ready==S_FALSE) return false;
            if (ready==S_OK && !clock.Disjoint && clock.Frequency &&
                ctx->GetData(start.Get(),&a,sizeof a,flags)==S_OK &&
                ctx->GetData(end.Get(),&b,sizeof b,flags)==S_OK && b>=a) {
                const auto elapsed=1000.0*(b-a)/clock.Frequency;
                const auto delay=FrameMillis(FrameTick()-issued);
                if (++completed%8==0 || elapsed>=16 || delay>=60) {
                    DXGI_QUERY_VIDEO_MEMORY_INFO local{}, shared{};
                    if (adapter) {
                        adapter->QueryVideoMemoryInfo(0,DXGI_MEMORY_SEGMENT_GROUP_LOCAL,&local);
                        adapter->QueryVideoMemoryInfo(0,DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,&shared);
                    }
                    TraceGpuDraw(mirror,elapsed,delay,local.CurrentUsage,local.Budget,shared.CurrentUsage,shared.Budget);
                }
            }
            issued=0;
        }
        if (cadence++%16) return false;
        ctx->Begin(disjoint.Get());
        ctx->End(start.Get());
        return true;
    }

    void End(ID3D11DeviceContext* ctx) {
        ctx->End(end.Get());
        ctx->End(disjoint.Get());
        issued=FrameTick();
    }
};
}

struct D3DScene {
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> recorder;
    ComPtr<ID3D11VertexShader> vertex;
    ComPtr<ID3D11PixelShader> pixel, cutout;
    ComPtr<ID3D11InputLayout> layout;
    ComPtr<ID3D11DepthStencilState> depth;
    ComPtr<ID3D11BlendState> blend;
    layered::Pass layers;
    bool layerNoted[2]{}, layerFailed{}, bakedDiffuse{};
    std::array<ComPtr<ID3D11RasterizerState>,3> raster;
    ComPtr<ID3D11Buffer> constants, selectedIndices;
    std::vector<Mesh> meshes;
    std::vector<AtlasAddress> addresses;
    std::array<Timestamp,2> timings;
    ComPtr<IDXGIAdapter3> adapter;
};

std::shared_ptr<D3DScene> UploadPackage(ID3D11Device* device, const std::vector<AtlasMaterial>& atlas,
    const std::vector<AtlasAddress>& addresses, const wchar_t* fsh) {
    TextureArchive archive;
    if (!device || !archive.Open(fsh) || atlas.empty() || addresses.empty()) {
        std::fputs("Package texture directory validation failed.\n", stderr);
        return {};
    }
    auto scene=std::make_shared<D3DScene>();
    scene->device=device;
    scene->bakedDiffuse=std::any_of(atlas.begin(),atlas.end(),[](const auto& group){return !group.diffuse.empty();});
    if (TraceFramePerformance()) {
        for (auto& sample:scene->timings) sample.Create(device);
        ComPtr<IDXGIDevice> dxgi;
        ComPtr<IDXGIAdapter> adapter;
        if (SUCCEEDED(device->QueryInterface(IID_PPV_ARGS(dxgi.GetAddressOf()))) &&
            SUCCEEDED(dxgi->GetAdapter(adapter.GetAddressOf()))) adapter.As(&scene->adapter);
    }
    scene->addresses=addresses;
    scene->meshes.resize(atlas.size());
    unsigned capacity=0;
    std::uint64_t residentTextureBytes=0;
    std::unordered_map<unsigned,Texture> textureCache;
    std::array<ComPtr<ID3D11SamplerState>,4> samplerCache;
    D3D11_SAMPLER_DESC sampler{};
    sampler.Filter=D3D11_FILTER_ANISOTROPIC;
    sampler.AddressW=D3D11_TEXTURE_ADDRESS_WRAP;
    sampler.MaxAnisotropy=8;
    sampler.ComparisonFunc=D3D11_COMPARISON_NEVER;
    sampler.MaxLOD=D3D11_FLOAT32_MAX;
    for (unsigned i=0;i<atlas.size();++i) {
        const auto& group=atlas[i];
        auto& mesh=scene->meshes[i];
        const auto id=Load<unsigned>(reinterpret_cast<const unsigned char*>(group.texture));
        const auto [texture,inserted]=textureCache.try_emplace(id);
        if (inserted && !archive.Upload(device,id,texture->second,residentTextureBytes)) {
            std::fprintf(stderr,"Package texture %.4s rejected.\n",group.texture);
            return {};
        }
        mesh.texture=texture->second;
        // Two materials may use the same SHPI image with different tiling.
        auto& state=samplerCache[(group.clampU?1:0) | (group.clampV?2:0)];
        if (!state) {
            sampler.AddressU=group.clampU ? D3D11_TEXTURE_ADDRESS_CLAMP : D3D11_TEXTURE_ADDRESS_WRAP;
            sampler.AddressV=group.clampV ? D3D11_TEXTURE_ADDRESS_CLAMP : D3D11_TEXTURE_ADDRESS_WRAP;
            if (FAILED(device->CreateSamplerState(&sampler,state.GetAddressOf()))) return {};
        }
        mesh.sampler=state;
        mesh.cutout=group.cutout;
        mesh.reciprocal=!mesh.texture.opaque && ReciprocalPairs(group);
        mesh.order=group.indices;
        mesh.ranges=group.ranges;
        mesh.selected.reserve(mesh.ranges.size());
        if (scene->bakedDiffuse) {
            if (group.diffuse.size()!=group.vertices.size()) return {};
            std::vector<PackageVertex> vertices;
            vertices.reserve(group.vertices.size());
            for (std::size_t i=0;i<group.vertices.size();++i)
                vertices.push_back({group.vertices[i],group.diffuse[i]});
            if (!Immutable(device,D3D11_BIND_VERTEX_BUFFER,vertices.data(),
                    vertices.size()*sizeof(PackageVertex),mesh.vertices.GetAddressOf())) return {};
        } else if (!Immutable(device,D3D11_BIND_VERTEX_BUFFER,group.vertices.data(),
                    group.vertices.size()*sizeof(dx11z::WorldAtlasVertex),mesh.vertices.GetAddressOf())) return {};
        if (!Immutable(device,D3D11_BIND_INDEX_BUFFER,group.indices.data(),
                group.indices.size()*sizeof(group.indices.front()),mesh.indices.GetAddressOf())) return {};
        capacity+=group.indices.size();
    }

    ComPtr<ID3DBlob> vs, ps, errors;
    constexpr unsigned flags=D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3;
    const D3D_SHADER_MACRO colored[]={{"BAKED_DIFFUSE","1"},{nullptr,nullptr}};
    const auto* defines=scene->bakedDiffuse?colored:nullptr;
    if (FAILED(D3DCompile(shader,sizeof shader,nullptr,defines,nullptr,"vs","vs_4_0",flags,0,vs.GetAddressOf(),errors.GetAddressOf())) ||
        FAILED(D3DCompile(shader,sizeof shader,nullptr,defines,nullptr,"ps","ps_4_0",flags,0,ps.GetAddressOf(),errors.ReleaseAndGetAddressOf()))) {
        if (errors) std::fputs(static_cast<const char*>(errors->GetBufferPointer()),stderr);
        return {};
    }
    if (FAILED(device->CreateVertexShader(vs->GetBufferPointer(),vs->GetBufferSize(),nullptr,scene->vertex.GetAddressOf())) ||
        FAILED(device->CreatePixelShader(ps->GetBufferPointer(),ps->GetBufferSize(),nullptr,scene->pixel.GetAddressOf()))) return {};
    if (std::any_of(atlas.begin(),atlas.end(),[](const auto& group){return group.cutout;})) {
        if (FAILED(D3DCompile(shader,sizeof shader,nullptr,defines,nullptr,"psCutout","ps_4_0",flags,0,
            ps.ReleaseAndGetAddressOf(),errors.ReleaseAndGetAddressOf())) ||
            FAILED(device->CreatePixelShader(ps->GetBufferPointer(),ps->GetBufferSize(),nullptr,
                scene->cutout.GetAddressOf()))) return {};
    }
    const D3D11_INPUT_ELEMENT_DESC attributes[] = {
        {"POSITION",0,DXGI_FORMAT_R32G32B32_FLOAT,0,0,D3D11_INPUT_PER_VERTEX_DATA,0},
        {"TEXCOORD",0,DXGI_FORMAT_R32G32_FLOAT,0,12,D3D11_INPUT_PER_VERTEX_DATA,0},
        {"COLOR",0,DXGI_FORMAT_R8G8B8A8_UNORM,0,20,D3D11_INPUT_PER_VERTEX_DATA,0}
    };
    if (FAILED(device->CreateInputLayout(attributes,scene->bakedDiffuse?3:2,vs->GetBufferPointer(),vs->GetBufferSize(),scene->layout.GetAddressOf())))
        return {};
    for (unsigned i=0;i<scene->raster.size();++i) {
        D3D11_RASTERIZER_DESC desc{};
        desc.FillMode=D3D11_FILL_SOLID;
        desc.CullMode=static_cast<D3D11_CULL_MODE>(i+1);
        desc.DepthClipEnable=desc.ScissorEnable=desc.MultisampleEnable=TRUE;
        if (FAILED(device->CreateRasterizerState(&desc,scene->raster[i].GetAddressOf()))) return {};
    }
    D3D11_DEPTH_STENCIL_DESC depth{};
    depth.DepthEnable=TRUE;
    depth.DepthWriteMask=D3D11_DEPTH_WRITE_MASK_ALL;
    depth.DepthFunc=D3D11_COMPARISON_LESS_EQUAL;
    if (FAILED(device->CreateDepthStencilState(&depth,scene->depth.GetAddressOf()))) return {};
    // Do not change Opaque-only packages, including ones with texture alpha.
    if (std::any_of(scene->meshes.begin(),scene->meshes.end(),[](const auto& mesh){
            return mesh.cutout && !mesh.texture.opaque;
        }) && !scene->layers.Create(device,depth)) return {};
    D3D11_BLEND_DESC blend{};
    blend.RenderTarget[0]={TRUE,D3D11_BLEND_SRC_ALPHA,D3D11_BLEND_INV_SRC_ALPHA,D3D11_BLEND_OP_ADD,
        D3D11_BLEND_ONE,D3D11_BLEND_INV_SRC_ALPHA,D3D11_BLEND_OP_ADD,D3D11_COLOR_WRITE_ENABLE_ALL};
    if (FAILED(device->CreateBlendState(&blend,scene->blend.GetAddressOf()))) return {};
    const D3D11_BUFFER_DESC params{sizeof(Projection),D3D11_USAGE_DYNAMIC,D3D11_BIND_CONSTANT_BUFFER,D3D11_CPU_ACCESS_WRITE,0,0};
    const D3D11_BUFFER_DESC selection{capacity*2,D3D11_USAGE_DYNAMIC,D3D11_BIND_INDEX_BUFFER,D3D11_CPU_ACCESS_WRITE,0,0};
    if (FAILED(device->CreateBuffer(&params,nullptr,scene->constants.GetAddressOf())) ||
        FAILED(device->CreateBuffer(&selection,nullptr,scene->selectedIndices.GetAddressOf()))) return {};
    return scene;
}

static bool RecordPackage(D3DScene& scene,ID3D11DeviceContext* ctx,ID3D11RenderTargetView* target,ID3D11DepthStencilView* depth,
    const D3D11_RECT& rect,const dx11z::WorldCamera& camera,unsigned logicalW,unsigned logicalH,
    unsigned w,unsigned h,const unsigned* selected,unsigned count,unsigned cull,
    bool diagnose,std::int64_t& preparation,std::int64_t& mapping) {
    ComPtr<ID3D11Device> device;
    ctx->GetDevice(device.GetAddressOf());
    if (device.Get()!=scene.device.Get() || !logicalW || !logicalH || !cull || cull>3) return false;
    Projection projection{};
    std::memcpy(projection.eye,camera.m_Eye,sizeof projection.eye);
    projection.mapping[0]=camera.m_Mapping[0]*2/logicalW;
    projection.mapping[1]=-camera.m_Mapping[1]*2/logicalH;
    projection.mapping[2]=camera.m_Mapping[2];
    projection.mapping[3]=camera.m_Mapping[3];
    projection.viewport[0]=2*(camera.m_ScreenOffset[0]+0.5f)/logicalW-1;
    projection.viewport[1]=1-2*(camera.m_ScreenOffset[1]+0.5f)/logicalH;
    for (const auto& row : projection.eye)
        if (!std::all_of(row,row+4,[](float v){return std::isfinite(v);})) return false;
    if (!std::all_of(projection.mapping,projection.mapping+4,[](float v){return std::isfinite(v);}) ||
        !std::isfinite(projection.viewport[0]) || !std::isfinite(projection.viewport[1]) ||
        projection.mapping[2]<=0 || projection.mapping[3]>=0) return false;
    const auto selectionStart=diagnose?FrameTick():0;
    D3D11_MAPPED_SUBRESOURCE map{};
    if (selected) {
        for (auto& mesh : scene.meshes) mesh.selected.clear();
        for (unsigned i=0;i<count;++i) {
            const auto* part=FindAtlasAddress(scene.addresses,selected[i]);
            if (!part || (i && selected[i]<=selected[i-1])) return false;
            scene.meshes[part->material].selected.push_back(part->range);
        }
        const auto mapStart=diagnose?FrameTick():0;
        const auto result=ctx->Map(scene.selectedIndices.Get(),0,D3D11_MAP_WRITE_DISCARD,0,&map);
        if (diagnose) mapping+=FrameTick()-mapStart;
        if (FAILED(result)) return false;
        auto* output=static_cast<std::uint16_t*>(map.pData);
        unsigned cursor=0;
        for (auto& mesh : scene.meshes) {
            mesh.first=cursor;
            for (const auto entry : mesh.selected) {
                const auto& range=mesh.ranges[entry];
                std::memcpy(output+cursor,mesh.order.data()+range.first,range.count*sizeof(*output));
                cursor+=range.count;
            }
            mesh.count=cursor-mesh.first;
        }
        ctx->Unmap(scene.selectedIndices.Get(),0);
    }
    const auto mapStart=diagnose?FrameTick():0;
    const auto result=ctx->Map(scene.constants.Get(),0,D3D11_MAP_WRITE_DISCARD,0,&map);
    if (diagnose) mapping+=FrameTick()-mapStart;
    if (FAILED(result)) return false;
    std::memcpy(map.pData,&projection,sizeof projection);
    ctx->Unmap(scene.constants.Get(),0);

    const bool layered=bool(scene.layers.solid);
    if (layered && !scene.layers.surfaces.Prepare(device.Get(),target,w,h)) {
        if (!scene.layerFailed) FrameDiagnosticsNote("Layered alpha surfaces unavailable; no package draw.\n");
        scene.layerFailed=true;
        return false;
    }
    if (diagnose) preparation=FrameTick()-selectionStart-mapping;
    const D3D11_VIEWPORT viewport{0,0,float(w),float(h),0,1};
    ctx->RSSetViewports(1,&viewport);
    ctx->RSSetScissorRects(1,&rect);
    ctx->RSSetState(scene.raster[cull-1].Get());
    ctx->OMSetRenderTargets(1,&target,depth);
    ctx->OMSetDepthStencilState(scene.depth.Get(),0);
    ctx->IASetInputLayout(scene.layout.Get());
    ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ctx->VSSetShader(scene.vertex.Get(),nullptr,0);
    ctx->VSSetConstantBuffers(0,1,scene.constants.GetAddressOf());
    ID3D11PixelShader* current=nullptr;
    ID3D11SamplerState* currentSampler=nullptr;
    const UINT stride=scene.bakedDiffuse?sizeof(PackageVertex):sizeof(dx11z::WorldAtlasVertex), offset=0;
    unsigned activeCull=cull;
    enum class Phase { Opaque, Legacy, Solid, Partial };
    auto draw=[&](Phase phase) {
        for (const auto& mesh : scene.meshes) {
            const unsigned indices=selected ? mesh.count : mesh.order.size();
            if (!indices || mesh.texture.opaque!=(phase==Phase::Opaque)) continue;
            if (mesh.sampler.Get()!=currentSampler) {
                currentSampler=mesh.sampler.Get();
                ctx->PSSetSamplers(0,1,&currentSampler);
            }
            auto* next=mesh.cutout ? scene.cutout.Get() : scene.pixel.Get();
            if (phase==Phase::Solid) next=scene.layers.solid.Get();
            if (phase==Phase::Partial)
                next=mesh.cutout ? scene.layers.cutout.Get() : scene.layers.regular.Get();
            if (next!=current) {
                ctx->PSSetShader(next,nullptr,0);
                current=next;
            }
            const unsigned mode=layered && mesh.reciprocal && cull==D3D11_CULL_NONE ?
                unsigned(D3D11_CULL_BACK) : cull;
            if (mode!=activeCull) {
                ctx->RSSetState(scene.raster[mode-1].Get());
                activeCull=mode;
            }
            ctx->IASetVertexBuffers(0,1,mesh.vertices.GetAddressOf(),&stride,&offset);
            ctx->IASetIndexBuffer(selected?scene.selectedIndices.Get():mesh.indices.Get(),DXGI_FORMAT_R16_UINT,0);
            ctx->PSSetShaderResources(0,1,mesh.texture.tile.GetAddressOf());
            ctx->DrawIndexed(indices,selected?mesh.first:0,0);
        }
    };
    ctx->OMSetBlendState(nullptr,nullptr,~0u);
    draw(Phase::Opaque);
    if (layered) {
        draw(Phase::Solid);
        scene.layers.Begin(ctx,depth);
        draw(Phase::Partial);
        scene.layers.Resolve(ctx,target,scene.blend.Get(),scene.raster[0].Get());
    } else {
        ctx->OMSetBlendState(scene.blend.Get(),nullptr,~0u);
        draw(Phase::Legacy);
    }
    return true;
}

bool DrawPackage(D3DScene& scene,ID3D11DeviceContext* immediate,ID3D11RenderTargetView* target,
    ID3D11DepthStencilView* depth,const D3D11_RECT& rect,const dx11z::WorldCamera& camera,
    unsigned logicalW,unsigned logicalH,unsigned w,unsigned h,bool mirror,
    const unsigned* selected,unsigned count,unsigned cull) {
    if (immediate->GetType()!=D3D11_DEVICE_CONTEXT_IMMEDIATE) return false;
    ComPtr<ID3D11Device> device;
    immediate->GetDevice(device.GetAddressOf());
    if (device.Get()!=scene.device.Get()) return false;
    if (!scene.recorder && FAILED(device->CreateDeferredContext(0,scene.recorder.GetAddressOf())))
        return false;

    const bool diagnose=TraceFramePerformance();
    const auto started=diagnose?FrameTick():0;
    std::int64_t preparation=0,mapping=0;
    const bool recorded=RecordPackage(scene,scene.recorder.Get(),target,depth,rect,camera,
        logicalW,logicalH,w,h,selected,count,cull,diagnose,preparation,mapping);
    // Finish even on preflight failure: recording may contain discarded maps.
    // If finishing fails, drop the entire recorder rather than carrying commands over.
    ComPtr<ID3D11CommandList> list;
    if (FAILED(scene.recorder->FinishCommandList(FALSE,list.GetAddressOf())) || !list) {
        scene.recorder.Reset();
        return false;
    }
    if (!recorded) return false;
    auto& timing=scene.timings[mirror];
    const bool sampled=diagnose && timing.Begin(immediate,scene.adapter.Get(),mirror);
    immediate->ExecuteCommandList(list.Get(),TRUE);
    if (diagnose) {
        const auto end=FrameTick();
        if (sampled) timing.End(immediate);
        if (scene.layers.solid && !scene.layerNoted[mirror]) {
            scene.layerNoted[mirror]=true;
            FrameDiagnosticsNote(mirror ? "Layered alpha: mirror WBOIT submitted.\n" :
                                          "Layered alpha: main WBOIT submitted.\n");
        }
        TracePackageDraw(mirror,FrameMillis(preparation),FrameMillis(mapping),
            FrameMillis(end-started-preparation-mapping));
    }
    return true;
}
}
