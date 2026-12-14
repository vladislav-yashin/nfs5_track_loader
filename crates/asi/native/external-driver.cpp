#include "external-driver.h"
#include "d3d11-package.h"
#include "frame-diagnostics.h"
#include <windows.h>
#include <bcrypt.h>
#include <d3d11_4.h>
#include <wrl/client.h>
#include <algorithm>
#include <array>
#include <cstring>
#include <memory>
#include <future>
#include <utility>
#include <cstdint>

namespace external {
using Microsoft::WRL::ComPtr;
namespace {
using Digest=std::array<unsigned char,32>;
struct Sha256 {
    BCRYPT_ALG_HANDLE provider{};
    BCRYPT_HASH_HANDLE hash{};
    Sha256() {
        if (BCryptOpenAlgorithmProvider(&provider,BCRYPT_SHA256_ALGORITHM,nullptr,0)==0 &&
            BCryptCreateHash(provider,&hash,nullptr,0,nullptr,0,0)!=0) hash=nullptr;
    }
    Sha256(const Sha256&)=delete;
    ~Sha256() {
        if (hash) BCryptDestroyHash(hash);
        if (provider) BCryptCloseAlgorithmProvider(provider,0);
    }
    bool Add(const unsigned char* data,std::size_t size) {
        return hash && BCryptHashData(hash,const_cast<unsigned char*>(data),size,0)==0;
    }
    bool Finish(Digest& result) {
        return hash && BCryptFinishHash(hash,result.data(),result.size(),0)==0;
    }
};

struct PackagePaths {
    const wchar_t* geometry;
    const wchar_t* textures;
};

extern "C" int NFS5TrackRenderPackageV1(PackagePaths*);

PackagePaths Selected() {
    PackagePaths selected{};
    return NFS5TrackRenderPackageV1(&selected) ? selected : PackagePaths{};
}
bool SameSelection(PackagePaths a, PackagePaths b) {
    // The loader returns stable pointers for each installed package.
    return a.geometry==b.geometry && a.textures==b.textures;
}

struct PreparedPackage {
    std::size_t size{};
    std::array<unsigned char,48> header{};
    Digest digest{};
    std::vector<AtlasMaterial> geometry;
    std::vector<AtlasAddress> addresses;
    std::shared_ptr<D3DScene> gpu;
};
struct PackageBinding {
    PackagePaths selected, preparing;
    std::future<PreparedPackage> pending;
    PreparedPackage active;
    ComPtr<ID3D11Device> device;
    bool requested{};
};
// Owned by the render thread after startup. Do not join the prep worker under
// the Windows loader lock if the process exits during asset preparation.
PackageBinding* gamePackage{};

bool LoaderSelectionMatches() {
    return (gamePackage && gamePackage->active.gpu &&
        SameSelection(gamePackage->selected,Selected()));
}
template<class T> bool Read(std::uintptr_t at, T& value) {
    SIZE_T got = 0;
    return at && ReadProcessMemory(GetCurrentProcess(), reinterpret_cast<void*>(at), &value, sizeof(value), &got)
        && got == sizeof(value);
}
constexpr unsigned driverSize = 215552;
constexpr std::uint64_t driverFingerprint = 0x2d7fe6cd46256c8cull;
constexpr unsigned char flushAnchor[] = {0x55,0x8b,0xec,0x83,0xec,0x24,0x53,0x56,0x8b,0xf1,0x57};
std::uintptr_t driverBase{};
DWORD driverThread{};

HRESULT WINAPI ObservePresent(IDXGISwapChain* swap,UINT interval,UINT flags) {
    const auto start=FrameTick();
    const auto result=swap->Present(interval,flags);
    const DWORD error=GetLastError();
    if (GetCurrentThreadId()==driverThread && !(flags&DXGI_PRESENT_TEST))
        TracePresent(FrameMillis(FrameTick()-start));
    SetLastError(error);
    return result;
}

void InstallPresentTrace(std::uintptr_t base) {
    if (!TraceFramePerformance()) return;
    constexpr std::array<unsigned char,7> stock{0x8b,0x11,0x50,0x51,0xff,0x52,0x20};
    const auto site=base+0x8910;
    std::array<unsigned char,7> bytes{};
    if (!Read(site,bytes) || bytes!=stock) {
        FrameDiagnosticsNote("DXGI Present timing unavailable: call site did not verify\n");
        return;
    }
    bytes={0x50,0x51,0xe8,0,0,0,0};
    const auto relative=static_cast<std::uint32_t>(reinterpret_cast<std::uintptr_t>(&ObservePresent)-(site+bytes.size()));
    std::memcpy(bytes.data()+3,&relative,sizeof relative);
    DWORD protection=0,ignored=0;
    auto* address=reinterpret_cast<void*>(site);
    if (!VirtualProtect(address,bytes.size(),PAGE_EXECUTE_READWRITE,&protection)) {
        FrameDiagnosticsNote("DXGI Present timing unavailable: call site is not writable\n");
        return;
    }
    std::memcpy(address,bytes.data(),bytes.size());
    if (!FlushInstructionCache(GetCurrentProcess(),address,bytes.size())) {
        std::memcpy(address,stock.data(),stock.size());
        FlushInstructionCache(GetCurrentProcess(),address,bytes.size());
        FrameDiagnosticsNote("DXGI Present timing unavailable: instruction cache flush failed\n");
    } else {
        FrameDiagnosticsNote("DXGI Present CPU timing armed\n");
    }
    VirtualProtect(address,bytes.size(),protection,&ignored);
}

std::uintptr_t DriverBase() {
    HMODULE h = GetModuleHandleW(L"dx11z.dll");
    const auto base = reinterpret_cast<std::uintptr_t>(h);
    if (!base) return 0;
    if (driverBase) return driverBase == base ? base : 0;
    wchar_t path[32768]{};
    const DWORD n = GetModuleFileNameW(h, path, static_cast<DWORD>(std::size(path)));
    if (!n || n >= std::size(path) || !GetProcAddress(h, "_THRASH_drawtrimesh@12")) return 0;
    HANDLE f = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (f == INVALID_HANDLE_VALUE) return 0;
    LARGE_INTEGER size{};
    std::array<unsigned char,4096> buffer{};
    std::uint64_t hash = 0xcbf29ce484222325ull;
    bool ok = GetFileSizeEx(f,&size) && size.QuadPart == driverSize;
    DWORD remaining = driverSize;
    while (ok && remaining) {
        const DWORD want = std::min<DWORD>(remaining, buffer.size());
        DWORD got = 0;
        ok = ReadFile(f,buffer.data(),want,&got,nullptr) && got==want;
        for (DWORD i=0;ok && i<got;++i) hash = (hash ^ buffer[i]) * 0x100000001b3ull;
        remaining -= want;
    }
    CloseHandle(f);
    std::array<unsigned char,sizeof(flushAnchor)> bytes{};
    if (!ok || hash != driverFingerprint || !Read(base+0x6cc5,bytes)
        || std::memcmp(bytes.data(),flushAnchor,bytes.size())
        || reinterpret_cast<std::uintptr_t>(GetProcAddress(h,"_THRASH_drawtrimesh@12")) != base+0xcd81
        || reinterpret_cast<std::uintptr_t>(GetProcAddress(h,"_THRASH_clip@16")) != base+0xca6d) return 0;
    driverThread = GetCurrentThreadId();
    driverBase = base;
    InstallPresentTrace(base);
    return base;
}
struct Frame {
    std::uintptr_t base{}, owner{};
    ID3D11DeviceContext* context{};
    ID3D11RenderTargetView* color{};
    ID3D11DepthStencilView* depth{};
    LONG w{}, h{};
    D3D11_RECT clip{};
    int view() const {
        if(w<=0 || h<=0 || clip.left<0 || clip.top<0 || clip.left>=clip.right || clip.top>=clip.bottom
            || clip.right>w || clip.bottom>h) return 0;
        return clip.left || clip.top || clip.right!=w || clip.bottom!=h ? 2 : 1;
    }
};

bool DriverContext(Frame& f) {
    f.base = DriverBase();
    if (!f.base || GetCurrentThreadId()!=driverThread || !Read(f.base+0x34a38,f.owner) || !f.owner) return false;
    return Read(f.owner+0x10,f.context) && f.context && f.context->GetType()==D3D11_DEVICE_CONTEXT_IMMEDIATE;
}

bool Live(Frame& f) {
    if (!LoaderSelectionMatches() || !DriverContext(f)) return false;
    return Read(f.owner+0x28,f.color) && f.color
        && Read(f.owner+0x38,f.depth) && f.depth
        && Read(f.owner+0x5c,f.w) && Read(f.owner+0x60,f.h)
        && Read(f.owner+0x89e0,f.clip) && f.w<=16384 && f.h<=16384 && f.view();
}

// The bridge deliberately only executes on the driver's immediate context
// with its own colour and depth currently bound. Restore all stock state
// rather than relying on private InvalidatePipeline flags.
struct ContextState {
    ComPtr<ID3D11Device> device;
    ComPtr<ID3DDeviceContextState> blank;
};
ContextState state;
struct Restore {
    ID3D11DeviceContext1* context;
    ComPtr<ID3DDeviceContextState> previous;
    ~Restore() { if (previous) context->SwapDeviceContextState(previous.Get(),nullptr); }
};

bool GetSurface(ID3D11View* view, D3D11_TEXTURE2D_DESC& desc) {
    ComPtr<ID3D11Resource> res;
    view->GetResource(res.GetAddressOf());
    ComPtr<ID3D11Texture2D> tex;
    if (!res || FAILED(res.As(&tex))) return false;
    tex->GetDesc(&desc);
    return desc.Width && desc.Height && desc.SampleDesc.Count;
}
int Submit(const dx11z::WorldCamera* camera, bool mirror, const unsigned* selected, unsigned count, unsigned cull,
    SubmitFailure* failure = nullptr) {
    if (failure) *failure = SubmitFailure::Target;
    Frame f{};
    if (!camera || !Live(f) || f.view()!=(mirror?2:1) || (mirror&&!selected)
        || (selected ? (!count || count>120000) : count!=0)) return 0;
    // Flush the unchanged stock driver's pre-existing queue before compositing.
    // The guarded version's helper uses thiscall and has no stack arguments.
    using Flush = void(__attribute__((thiscall)) *)(void*);
    const bool diagnose=TraceFramePerformance();
    const auto start=diagnose?FrameTick():0;
    reinterpret_cast<Flush>(f.base+0x6cc5)(reinterpret_cast<void*>(f.owner));
    const auto flushed=diagnose?FrameTick():0;
    ComPtr<ID3D11RenderTargetView> color;
    ComPtr<ID3D11DepthStencilView> depth;
    f.context->OMGetRenderTargets(1,color.GetAddressOf(),depth.GetAddressOf());
    if (color.Get()!=f.color || depth.Get()!=f.depth) return 0;
    D3D11_TEXTURE2D_DESC cd{}, dd{};
    if (!GetSurface(color.Get(),cd) || !GetSurface(depth.Get(),dd) || cd.Width!=dd.Width
        || cd.Height!=dd.Height || cd.SampleDesc.Count!=dd.SampleDesc.Count
        || cd.Width>16384 || cd.Height>16384) return 0;
    const auto scale = [](LONG n,UINT target,LONG source) {return static_cast<LONG>(std::int64_t(n)*target/source);};
    const D3D11_RECT clip{scale(f.clip.left,cd.Width,f.w),scale(f.clip.top,cd.Height,f.h),
        scale(f.clip.right,cd.Width,f.w),scale(f.clip.bottom,cd.Height,f.h)};
    ComPtr<ID3D11Device> dev;
    f.context->GetDevice(dev.GetAddressOf());
    const int result=DrawWithPreservedState(dev.Get(),f.context,color.Get(),depth.Get(),clip,camera,
        f.w,f.h,cd.Width,cd.Height,cd.SampleDesc.Count,mirror,selected,count,cull,failure);
    if (diagnose) TraceSubmission(mirror,FrameMillis(flushed-start),FrameMillis(FrameTick()-flushed));
    return result;
}
}
std::size_t CrpSize(){return gamePackage ? gamePackage->active.size : 0;}

bool MappedCrpStillPresent(const void* allocation){
    if(!allocation||!LoaderSelectionMatches())return false;
    MEMORY_BASIC_INFORMATION info{};
    if(!VirtualQuery(allocation,&info,sizeof(info)) || info.AllocationBase!=allocation
       || info.BaseAddress!=allocation || info.State!=MEM_COMMIT || info.Type!=MEM_MAPPED
       || (info.Protect&(PAGE_NOACCESS|PAGE_GUARD))) return false;
    std::array<unsigned char,48> header{};
    return Read(reinterpret_cast<std::uintptr_t>(allocation),header)
        && header==gamePackage->active.header;
}

bool MatchMappedCrp(const void* allocation){
    if(!MappedCrpStillPresent(allocation)) return false;
    // Verify the whole mapped package once per binding, without retaining a
    // second copy of the CRP in the game's limited x86 address space.
    const auto sourceSize=CrpSize();
    Sha256 hash;
    const auto at=static_cast<const unsigned char*>(allocation);
    std::array<unsigned char,65536> data{};
    for(std::size_t i=0;i<sourceSize;){
        MEMORY_BASIC_INFORMATION info{};
        if(!VirtualQuery(at+i,&info,sizeof(info)) || info.AllocationBase!=allocation
           || info.State!=MEM_COMMIT || (info.Protect&(PAGE_NOACCESS|PAGE_GUARD))) return false;
        const auto address=reinterpret_cast<std::uintptr_t>(at+i);
        const auto boundary=reinterpret_cast<std::uintptr_t>(info.BaseAddress)+info.RegionSize;
        if(boundary<=address)return false;
        const std::size_t extent=boundary-address;
        const auto n=std::min({extent,data.size(),sourceSize-i});
        SIZE_T got=0;
        if(!n||!ReadProcessMemory(GetCurrentProcess(),at+i,data.data(),n,&got)
            || got!=n || !hash.Add(data.data(),n))return false;
        i+=n;
    }
    Digest actual{};
    return hash.Finish(actual) && actual==gamePackage->active.digest;
}
void BeginPackageRendering() {
    if (!gamePackage) gamePackage = new PackageBinding;
}
namespace {
template<std::size_t MarkerBytes>
bool HasDigestMarker(const wchar_t* geometry, const Digest& digest, const wchar_t* extension,
                     bool (*matches)(std::span<const unsigned char>, const Digest&)) {
    // Opt in once during asynchronous preparation. The marker contains no
    // paths and is never needed for package discovery or acceleration.
    const std::wstring path=std::wstring(geometry)+extension;
    const auto raw=CreateFileW(path.c_str(),GENERIC_READ,FILE_SHARE_READ|FILE_SHARE_DELETE,
                               nullptr,OPEN_EXISTING,FILE_FLAG_OPEN_REPARSE_POINT,nullptr);
    if (raw==INVALID_HANDLE_VALUE) return false;
    std::unique_ptr<void,decltype(&CloseHandle)> input(raw,CloseHandle);
    BY_HANDLE_FILE_INFORMATION info{};
    if (GetFileType(raw)!=FILE_TYPE_DISK || !GetFileInformationByHandle(raw,&info) ||
        (info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY|FILE_ATTRIBUTE_REPARSE_POINT)) ||
        info.nFileSizeHigh!=0 || info.nFileSizeLow!=MarkerBytes) return false;
    std::array<unsigned char,MarkerBytes> marker{};
    DWORD count=0;
    return ReadFile(raw,marker.data(),static_cast<DWORD>(marker.size()),&count,nullptr) &&
        count==marker.size() && matches(marker,digest);
}

bool PrepareGeometry(PreparedPackage& loaded,const wchar_t* path) {
    using Handle=std::unique_ptr<void,decltype(&CloseHandle)>;
    const auto raw=CreateFileW(path,GENERIC_READ,FILE_SHARE_READ|FILE_SHARE_DELETE,
                               nullptr,OPEN_EXISTING,FILE_ATTRIBUTE_NORMAL,nullptr);
    if (raw==INVALID_HANDLE_VALUE) return false;
    Handle input(raw,CloseHandle);
    LARGE_INTEGER size{};
    if (!GetFileSizeEx(input.get(),&size) || size.QuadPart<64 ||
        size.QuadPart>MaxPackageGeometryBytes) return false;
    Handle mapping(CreateFileMappingW(input.get(),nullptr,PAGE_READONLY,0,0,nullptr),CloseHandle);
    if (!mapping) return false;
    std::unique_ptr<const void,decltype(&UnmapViewOfFile)> view(
        MapViewOfFile(mapping.get(),FILE_MAP_READ,0,0,0),UnmapViewOfFile);
    if (!view) return false;
    loaded.size=static_cast<std::size_t>(size.QuadPart);
    const auto bytes=static_cast<const unsigned char*>(view.get());
    std::memcpy(loaded.header.data(),bytes,loaded.header.size());
    Sha256 hash;
    if (!hash.Add(bytes,loaded.size) || !hash.Finish(loaded.digest)) return false;
    const bool materialAddressing=HasDigestMarker<SamplerMarkerBytes>(path,loaded.digest,L".samplers",MatchesSamplerMarker);
    constexpr std::size_t diffuseMarkerBytes=sizeof("NFS5-CRP-DIFFUSE-1 ")-1+64+1;
    const bool bakedDiffuse=HasDigestMarker<diffuseMarkerBytes>(path,loaded.digest,L".diffuse",MatchesDiffuseMarker);
    return ReadPackageGeometry({bytes,loaded.size},loaded.geometry,materialAddressing,bakedDiffuse) &&
        BuildAtlasDirectory(loaded.geometry,loaded.addresses,loaded.size);
}
PreparedPackage Prepare(PackagePaths paths, ComPtr<ID3D11Device> device) {
    PreparedPackage loaded;
    if (!PrepareGeometry(loaded,paths.geometry)) {
        std::fputs("Package geometry validation failed.\n", stderr);
        return {};
    }
    if (device) {
        loaded.gpu=UploadPackage(device.Get(),loaded.geometry,loaded.addresses,paths.textures);
        if (!loaded.gpu) {
            std::fputs("Package GPU preparation failed.\n", stderr);
            return {};
        }
    }
    return loaded;
}
}

PackageUpdate PollPackage(std::vector<AtlasMaterial>& geometry, std::vector<AtlasAddress>& directory) {
    Frame frame{};
    ComPtr<ID3D11Device> device;
    if (Selected().geometry && DriverContext(frame)) frame.context->GetDevice(device.GetAddressOf());
    return PollPackageForDevice(device.Get(),geometry,directory);
}

PackageUpdate PollPackageForDevice(ID3D11Device* supplied, std::vector<AtlasMaterial>& geometry,
    std::vector<AtlasAddress>& directory) {
    if (!gamePackage) return PackageUpdate::None;
    auto& binding=*gamePackage;
    const auto selected=Selected();
    ComPtr<ID3D11Device> device;
    if (selected.geometry) device=supplied;
    if (!SameSelection(binding.selected,selected) || binding.device.Get()!=device.Get()) {
        const bool active=binding.active.gpu!=nullptr;
        binding.active={};
        state={};
        binding.selected=selected;
        binding.device=device;
        binding.requested=false;
        if (active) return PackageUpdate::Cleared;
    }
    try {
        if (binding.pending.valid()) {
            if (binding.pending.wait_for(std::chrono::seconds(0))!=std::future_status::ready)
                return PackageUpdate::None;
            auto ready=binding.pending.get();
            if (SameSelection(binding.preparing,selected) && binding.requested) {
                if (!ready.size) return PackageUpdate::Unsupported;
                if (!ready.gpu)
                    ready.gpu=UploadPackage(device.Get(),ready.geometry,ready.addresses,selected.textures);
                if (!ready.gpu) return PackageUpdate::Unsupported;
                geometry=std::move(ready.geometry);
                directory=std::move(ready.addresses);
                binding.active=std::move(ready);
                return PackageUpdate::Ready;
            }
        }
        if (!binding.requested && selected.geometry && selected.textures && device) {
            binding.preparing=selected;
            binding.requested=true;
            const bool singleThreaded=(device->GetCreationFlags()&D3D11_CREATE_DEVICE_SINGLETHREADED)!=0;
            binding.pending=std::async(std::launch::async,Prepare,selected,
                singleThreaded ? ComPtr<ID3D11Device>{} : device);
        }
    } catch (...) {
        return PackageUpdate::Unsupported;
    }
    return PackageUpdate::None;
}
MirrorProbeState CheckMirrorProbe() {
    Frame f{};
    if (!Live(f) || f.view()!=2) return MirrorProbeState::View;
    float bias{};
    std::array<unsigned char,3> flags{};
    if (!Read(f.owner+0x88a0,bias)) return MirrorProbeState::StateRead;
    if (bias!=0.0f) return MirrorProbeState::Bias;
    if (!Read(f.owner+0x88a4,flags)) return MirrorProbeState::StateRead;
    if (std::any_of(flags.begin(),flags.end(),[](auto n){return n!=0;})) return MirrorProbeState::Flags;
    return MirrorProbeState::Ready;
}
bool AllowMirrorProbe() { return CheckMirrorProbe()==MirrorProbeState::Ready; }

int DrawWithPreservedState(ID3D11Device* device,ID3D11DeviceContext* context,
    ID3D11RenderTargetView* target,ID3D11DepthStencilView* depth,const D3D11_RECT& clip,
    const dx11z::WorldCamera* camera,UINT logicalW,UINT logicalH,UINT width,UINT height,UINT samples,
    bool mirror,const UINT* selected,UINT count,UINT cull,SubmitFailure* failure) {
    if (failure) *failure = SubmitFailure::Target;
    if (!device || !context || !target || !depth || !camera || !logicalW || !logicalH
        || !width || !height || !samples || clip.left<0 || clip.top<0 || clip.right<=clip.left
        || clip.bottom<=clip.top || UINT(clip.right)>width || UINT(clip.bottom)>height) return 0;
    if (failure) *failure = SubmitFailure::Context;
    ComPtr<ID3D11DeviceContext1> immediate;
    if (FAILED(context->QueryInterface(IID_PPV_ARGS(immediate.GetAddressOf())))) return 0;
    if (!state.blank || state.device.Get()!=device) {
        ComPtr<ID3D11Device1> extended;
        if (FAILED(device->QueryInterface(IID_PPV_ARGS(extended.GetAddressOf())))) return 0;
        D3D_FEATURE_LEVEL level=device->GetFeatureLevel();
        ContextState ready{};
        if (FAILED(extended->CreateDeviceContextState(0,&level,1,D3D11_SDK_VERSION,
           __uuidof(ID3D11Device),nullptr,ready.blank.GetAddressOf()))) return 0;
        ready.device=device;
        state=std::move(ready);
    }
    Restore restore{immediate.Get(),{}};
    immediate->SwapDeviceContextState(state.blank.Get(),restore.previous.GetAddressOf());
    if (!LoaderSelectionMatches()) return 0;
    const bool drawn=DrawPackage(*gamePackage->active.gpu,context,target,depth,clip,*camera,
        logicalW,logicalH,width,height,mirror,selected,count,cull);
    if (failure) *failure=drawn ? SubmitFailure::None : SubmitFailure::RendererPending;
    return drawn;
}
int WINAPI GpuTrack(const dx11z::WorldCamera* camera,const unsigned* selected,unsigned count) {
    return Submit(camera,false,selected,count,1);
}
int WINAPI GpuView() { Frame f{}; return Live(f)?f.view():0; }
int WINAPI GpuMirrorTrack(const dx11z::WorldCamera* camera,const unsigned* selected,unsigned count,unsigned cull,
    SubmitFailure& failure) {
    if (!selected || !count) { failure=SubmitFailure::RendererPending; return 0; }
    return Submit(camera,true,selected,count,cull,&failure);
}
int WINAPI GetGpuTrackClip(D3D11_RECT* out) {
    Frame f{};
    if (!out || !Live(f) || f.view()!=2) return 0;
    *out = f.clip;
    return 1;
}
}
