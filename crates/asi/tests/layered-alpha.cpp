// Standalone x86 D3D11 test. Synthetic SHPI data only; no game or game assets.
#include "d3d11-package.h"
#include "layered-alpha.h"
#include <wrl/client.h>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <stdexcept>
using Microsoft::WRL::ComPtr;

namespace {
void Check(bool ok,const char* message) {
    if (!ok) throw std::runtime_error(message);
}

constexpr unsigned size=32;
constexpr unsigned magenta=0xffff00ff;
constexpr D3D11_RECT whole{0,0,size,size}, window{8,8,24,24};

void WriteTiles(const std::filesystem::path& path) {
    // The final tile is a 2x2 address probe. Other tiles are 2x1.
    constexpr unsigned tiles[][2]={
        {0xffff0000,0xffff0000}, // red solid backdrop
        {0x0a0000ff,0x0a0000ff}, // blue, at the FullAmbient threshold
        {0x0b0000ff,0x0b0000ff}, // blue, just over it
        {0x800000ff,0x800000ff}, // blue fence
        {0x8000ff00,0x8000ff00}, // green foliage
        {0xff00ff00,0x0000ff00}, // opaque trunk in an alpha texture
        {0xffff0000,0x00ff0000}, // minified cutout
        {0xffff0000,0xff00ff00}  // first row; second row is blue, yellow
    };
    constexpr unsigned count=std::size(tiles);
    std::vector<unsigned> data{0x49504853,0,count,0};
    for (unsigned i=0;i<count;++i) {
        data.push_back(i+1);
        data.push_back(16+8*count+24*i+(i==7?4u:0u)); // tile 7 has a mip
    }
    for (unsigned i=0;i<count;++i) {
        const bool mip=i==6, grid=i==7;
        data.insert(data.end(),{0x7d,grid?0x20002u:0x10002u,0,mip?0x10000000u:0u,tiles[i][0],tiles[i][1]});
        if (mip) data.push_back(0x80ff0000);
        if (grid) data.insert(data.end(),{0xff0000ff,0xffffff00});
    }
    data[1]=data.size()*sizeof(unsigned);
    Check(!std::filesystem::exists(path),"expected a fresh fixture path");
    std::ofstream out(path,std::ios::binary);
    out.write(reinterpret_cast<const char*>(data.data()),data[1]);
    out.close();
    Check(out.good(),"could not write fixture");
}

struct Scene {
    std::vector<AtlasMaterial> atlas;
    void Add(unsigned tex,float z,bool cutout,bool paired=true,bool reverse=false,float uv=.25f) {
        const unsigned i=atlas.size();
        auto& m=atlas.emplace_back();
        m.material=i;
        m.cutout=cutout;
        std::memcpy(m.texture,&tex,4);
        m.vertices={{{-z,-z,z},{uv,0}},{{z,-z,z},{uv,0}},{{0,z,z},{uv,0}}};
        if (tex==7) m.vertices[1].m_Uv[0]=256; // force lower mip
        m.indices={0,1,2};
        if (paired) m.indices.insert(m.indices.end(),{0,2,1});
        if (reverse) std::reverse(m.indices.begin()+1,m.indices.begin()+3);
        if (reverse && paired) std::reverse(m.indices.begin()+4,m.indices.end());
        m.ranges={{1,i,16+i*16,0,static_cast<unsigned>(m.indices.size()),{},{}}};
    }
    std::shared_ptr<external::D3DScene> Upload(ID3D11Device* device,const wchar_t* path) {
        std::vector<AtlasAddress> addresses;
        Check(BuildAtlasDirectory(atlas,addresses,1024),"directory rejected");
        auto scene=external::UploadPackage(device,atlas,addresses,path);
        Check(bool(scene),"upload failed");
        return scene;
    }
};

struct Probe {
    ID3D11DeviceContext* ctx;
    ComPtr<ID3D11Texture2D> color, depth, resolved, staging;
    ComPtr<ID3D11RenderTargetView> target;
    ComPtr<ID3D11DepthStencilView> depthTarget;
    dx11z::WorldCamera view{};

    Probe(ID3D11Device* device,ID3D11DeviceContext* context,unsigned samples) : ctx(context) {
        D3D11_TEXTURE2D_DESC desc{size,size,1,1,DXGI_FORMAT_B8G8R8A8_UNORM,{samples,0},D3D11_USAGE_DEFAULT,D3D11_BIND_RENDER_TARGET,0,0};
        Check(SUCCEEDED(device->CreateTexture2D(&desc,nullptr,color.GetAddressOf())) &&
            SUCCEEDED(device->CreateRenderTargetView(color.Get(),nullptr,target.GetAddressOf())),"target");
        desc.Format=DXGI_FORMAT_D24_UNORM_S8_UINT;
        desc.BindFlags=D3D11_BIND_DEPTH_STENCIL;
        Check(SUCCEEDED(device->CreateTexture2D(&desc,nullptr,depth.GetAddressOf())) &&
            SUCCEEDED(device->CreateDepthStencilView(depth.Get(),nullptr,depthTarget.GetAddressOf())),"depth");
        desc.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.BindFlags=0;
        desc.SampleDesc.Count=1;
        if (samples>1) Check(SUCCEEDED(device->CreateTexture2D(&desc,nullptr,resolved.GetAddressOf())),"resolve");
        desc.Usage=D3D11_USAGE_STAGING;
        desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
        Check(SUCCEEDED(device->CreateTexture2D(&desc,nullptr,staging.GetAddressOf())),"readback");
        view.m_Eye[0][0]=view.m_Eye[1][1]=view.m_Eye[2][2]=1;
        view.m_Mapping[0]=view.m_Mapping[1]=size*.5f;
        view.m_Mapping[2]=1.00001f; view.m_Mapping[3]=-.2f;
        view.m_ScreenOffset[0]=view.m_ScreenOffset[1]=size*.5f;
    }

    unsigned Pixel(external::D3DScene& scene,std::initializer_list<unsigned> selection={},
                   unsigned cull=1,float z=1,bool valid=true) {
        const float clear[]{1,0,1,1};
        ctx->ClearRenderTargetView(target.Get(),clear);
        ctx->ClearDepthStencilView(depthTarget.Get(),D3D11_CLEAR_DEPTH,z,0);
        const bool mirror=selection.size()!=0;
        const auto rect=mirror?window:whole;
        // The game enters the bridge with its own colour, depth and raster state bound.
        const D3D11_VIEWPORT stockViewport{1,2,16,19,.1f,.9f};
        const D3D11_RECT stockScissor{2,3,14,18};
        ctx->OMSetRenderTargets(1,target.GetAddressOf(),depthTarget.Get());
        ctx->RSSetViewports(1,&stockViewport);
        ctx->RSSetScissorRects(1,&stockScissor);
        Check(external::DrawPackage(scene,ctx,target.Get(),depthTarget.Get(),rect,view,
            size,size,size,size,mirror,mirror?selection.begin():nullptr,selection.size(),cull)==valid,"submission");
        ComPtr<ID3D11RenderTargetView> restoredTarget;
        ComPtr<ID3D11DepthStencilView> restoredDepth;
        ctx->OMGetRenderTargets(1,restoredTarget.GetAddressOf(),restoredDepth.GetAddressOf());
        Check(restoredTarget.Get()==target.Get() && restoredDepth.Get()==depthTarget.Get(),"stock OM state");
        D3D11_VIEWPORT restoredViewport{};
        D3D11_RECT restoredScissor{};
        UINT viewCount=1,scissorCount=1;
        ctx->RSGetViewports(&viewCount,&restoredViewport);
        ctx->RSGetScissorRects(&scissorCount,&restoredScissor);
        Check(viewCount==1 && scissorCount==1 &&
            !std::memcmp(&restoredViewport,&stockViewport,sizeof stockViewport) &&
            !std::memcmp(&restoredScissor,&stockScissor,sizeof stockScissor),"stock raster state");
        ctx->OMSetRenderTargets(0,nullptr,nullptr);
        if (resolved) ctx->ResolveSubresource(resolved.Get(),0,color.Get(),0,DXGI_FORMAT_B8G8R8A8_UNORM);
        ctx->CopyResource(staging.Get(),resolved?resolved.Get():color.Get());
        D3D11_MAPPED_SUBRESOURCE map{};
        Check(SUCCEEDED(ctx->Map(staging.Get(),0,D3D11_MAP_READ,0,&map)),"map");
        unsigned pixel=0;
        for (int y=0;y<int(size);++y) {
            const auto* row=reinterpret_cast<unsigned*>(static_cast<unsigned char*>(map.pData)+y*map.RowPitch);
            for (int x=0;x<int(size);++x) {
                if (y<rect.top || y>=rect.bottom || x<rect.left || x>=rect.right)
                    Check(row[x]==magenta,"scissor leak");
                if (x==16 && y==16) pixel=row[x];
            }
        }
        ctx->Unmap(staging.Get(),0);
        return pixel;
    }
};

void Expect(unsigned actual,unsigned expected,const char* what) {
    for (unsigned shift=0;shift<32;shift+=8) {
        if (std::abs(int((actual>>shift)&255)-int((expected>>shift)&255))<=2) continue;
        std::fprintf(stderr,"%s: %08x vs %08x\n",what,actual,expected);
        throw std::runtime_error("pixel mismatch");
    }
}
}

int wmain(int argc,wchar_t** argv) try {
    Check(argc==2 || argc==3,"fixture path [hardware]");
    WriteTiles(argv[1]);
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> ctx;
    const auto type=argc==3?D3D_DRIVER_TYPE_HARDWARE:D3D_DRIVER_TYPE_WARP;
    Check(SUCCEEDED(D3D11CreateDevice(nullptr,type,nullptr,0,nullptr,0,D3D11_SDK_VERSION,
        device.GetAddressOf(),nullptr,ctx.GetAddressOf())),"D3D11 device");
    Check(!external::layered::Supported(device.Get(),16384,16384,{1,0}),"surface budget bypassed");
    Check(!external::layered::Supported(device.Get(),32,32,{3,0}),"invalid MSAA accepted");
    Check(!external::layered::Supported(device.Get(),32,32,{4,0xdeadbeef}),"invalid quality accepted");
    Scene sources;
    sources.Add(1,4,false); // 16
    sources.Add(2,1,true);  // 32
    sources.Add(3,1,true);  // 48
    sources.Add(4,1,true);  // 64
    sources.Add(5,2,true);  // 80
    sources.Add(6,2,true);  // 96
    sources.Add(6,2,true,true,false,.75f); // 112, hole
    sources.Add(2,1,false); // 128, Opaque texture at a=10
    sources.Add(4,1,true,false,true); // 144, unpaired
    sources.Add(7,1,true); // 160, lower mip
    sources.Add(4,3,true); // 176, behind solid texel
    auto scene=sources.Upload(device.Get(),argv[1]);
    Scene reversed;
    reversed.Add(5,2,true,true,true);
    reversed.Add(4,1,true,true,true);
    reversed.Add(1,4,false);
    auto swapped=reversed.Upload(device.Get(),argv[1]);
    Scene legacy;
    legacy.Add(4,1,false);
    legacy.Add(1,4,false);
    auto old=legacy.Upload(device.Get(),argv[1]);
    Scene addressing;
    for (unsigned index=0;index<4;++index) {
        addressing.Add(8,4.f-index,false,true,false,1.25f);
        auto& m=addressing.atlas.back();
        for (auto& vertex : m.vertices) vertex.m_Uv[1]=-1173.25f;
        m.clampU=(index&1)!=0;
        m.clampV=(index&2)!=0;
    }
    auto grid=addressing.Upload(device.Get(),argv[1]);
    Scene strip;
    strip.Add(1,4,false);
    strip.Add(6,1,true,true,false,1.f); // duplicate image, filtered over U=1
    strip.Add(6,1,true,true,false,1.f);
    strip.atlas.back().clampU=true;
    auto edge=strip.Upload(device.Get(),argv[1]);
    for (unsigned samples : {1u,4u,1u}) {
        Probe probe(device.Get(),ctx.Get(),samples);
        // Force preflight failure. Not even the solid backdrop may be drawn.
        const float clear[]{1,0,1,1};
        probe.ctx->ClearRenderTargetView(probe.target.Get(),clear);
        probe.ctx->ClearDepthStencilView(probe.depthTarget.Get(),D3D11_CLEAR_DEPTH,1,0);
        Check(!external::DrawPackage(*scene,ctx.Get(),probe.target.Get(),probe.depthTarget.Get(),
            whole,probe.view,size,size,size+1,size,false,nullptr,0,1),"surface mismatch");
        if (probe.resolved) ctx->ResolveSubresource(probe.resolved.Get(),0,probe.color.Get(),0,DXGI_FORMAT_B8G8R8A8_UNORM);
        ctx->CopyResource(probe.staging.Get(),probe.resolved?probe.resolved.Get():probe.color.Get());
        D3D11_MAPPED_SUBRESOURCE map{};
        Check(SUCCEEDED(ctx->Map(probe.staging.Get(),0,D3D11_MAP_READ,0,&map)),"fallback readback");
        Check(*(static_cast<unsigned*>(map.pData)+16*map.RowPitch/4+16)==magenta,"partial draw on failure");
        ctx->Unmap(probe.staging.Get(),0);
        Expect(probe.Pixel(*scene,{16,32,96}),0xff00ff00,"threshold rejected");
        Expect(probe.Pixel(*scene,{16,48,96}),0xff00f40b,"threshold accepted without losing trunk");
        Expect(probe.Pixel(*scene,{16,96,128}),0xff00f50a,"Opaque alpha test preserved");
        Expect(probe.Pixel(*scene,{16,64,96}),0xff007f80,"trunk behind translucent mesh");
        Expect(probe.Pixel(*scene,{16,64,112}),0xff7f0080,"empty trunk texel");
        Expect(probe.Pixel(*scene,{16,96,176}),0xff00ff00,"occluded layer");
        Expect(probe.Pixel(*scene,{16,96,160}),0xff807f00,"mip-filtered cutout");
        Expect(probe.Pixel(*scene,{16,80,144}),0xff406060,"unpaired triangle");
        for (unsigned cull : {1u,2u,3u}) {
            Expect(probe.Pixel(*scene,{16,64,80},cull),0xff406060,"two partial layers");
            Expect(probe.Pixel(*swapped,{},cull),0xff406060,"reversed order and winding");
        }
        Expect(probe.Pixel(*scene,{16,64,80},1,.1f),magenta,"native depth occlusion");
        Expect(probe.Pixel(*scene,{80,16},1,1,false),magenta,"invalid selection");
        Expect(probe.Pixel(*old),0xff3f00c0,"Opaque-only rendering unchanged");
        // The same image must not leak its sampler across materials or views.
        Expect(probe.Pixel(*grid,{16}),0xff0000ff,"repeat both axes");
        Expect(probe.Pixel(*grid,{32}),0xffffff00,"clamp U, repeat negative V");
        Expect(probe.Pixel(*grid,{48}),0xffff0000,"repeat U, clamp V");
        Expect(probe.Pixel(*grid,{64}),0xff00ff00,"clamp both axes");
        Expect(probe.Pixel(*grid),0xff00ff00,"main view, nearest clamped material");
        Expect(probe.Pixel(*edge,{16,32}),0xff807f00,"wrapped alpha bleeds across U");
        Expect(probe.Pixel(*edge,{16,48}),0xffff0000,"clamped alpha stays transparent");
        Expect(probe.Pixel(*edge,{16,32}),0xff807f00,"wrapped material restored");
        std::printf("Layered transparency tests passed, %ux MSAA.\n",samples);
    }
    return 0;
} catch(const std::exception& e) {
    std::fprintf(stderr,"%s\n",e.what());
    return 1;
}
