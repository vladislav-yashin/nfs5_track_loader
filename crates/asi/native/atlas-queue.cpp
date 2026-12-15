#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <algorithm>
#include <array>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <cwchar>
#include <filesystem>
#include <fstream>
constexpr DWORD gameTimestamp = 0x393c2e8f;
constexpr DWORD gameImageSize = 0x002e3000;
#include "sites.h"
struct CrpDrawPart { std::uint32_t tag, meta, corners, relative; };
#include "native-batch.h"
#include "world-atlas.h"
#include "external-driver.h"
#include "frame-diagnostics.h"
#include "view-transform-state.h"
#include "native-mirror-clip.h"
#include "native-track-draws.h"

namespace {

bool Readable(const void* ptr,std::size_t size) {
    if(!ptr) return false;
    MEMORY_BASIC_INFORMATION info{};
    if(!VirtualQuery(ptr,&info,sizeof(info)) || info.State!=MEM_COMMIT ||
        (info.Protect&(PAGE_NOACCESS|PAGE_GUARD)))return false;
    const auto start=reinterpret_cast<std::uintptr_t>(ptr);
    const auto last=reinterpret_cast<std::uintptr_t>(info.BaseAddress)+info.RegionSize;
    return start<=last && size<=last-start;
}

bool diagnostics=false;
void (*reportStatus)(int)=nullptr;
void AppendLine(const char* bytes,unsigned size) {
    wchar_t path[MAX_PATH]{};
    const DWORD length=GetModuleFileNameW(nullptr,path,MAX_PATH);
    if(!length||length>=MAX_PATH-50)return;
    auto* slash=std::wcsrchr(path,L'\\');
    if(!slash)return;
    std::swprintf(slash+1,49,L"nfs5-atlas-queue-%lu.log",static_cast<unsigned long>(GetCurrentProcessId()));
    const HANDLE log=CreateFileW(path,FILE_APPEND_DATA,FILE_SHARE_READ|FILE_SHARE_WRITE,nullptr,OPEN_ALWAYS,FILE_ATTRIBUTE_NORMAL,nullptr);
    if(log==INVALID_HANDLE_VALUE)return;
    DWORD written=0;
    WriteFile(log,bytes,size,&written,nullptr);
    CloseHandle(log);
}

}
namespace {
using dx11z::WorldCamera;
struct LiveDraw {
    const CrpDrawPart* part=nullptr;
    const void* owner=nullptr;
    const AtlasAddress* address=nullptr;
    CrpDrawPart header{};

};
std::vector<AtlasMaterial> atlas;
std::vector<AtlasAddress> directory;
std::array<LiveDraw,65536> live{};
std::uintptr_t archiveBase=0;
bool atlasFailed=false;
unsigned scans=0;
unsigned frameNumber=0,gatherMatches=0,submitMatches=0;

struct WarmProbe {
    LiveDraw* draw=nullptr;
    const unsigned char* positions=nullptr;
    const std::uint8_t* order=nullptr;
    unsigned corners=0;
} probe;

bool nativeMirrorView=false;
bool mirrorClipValid=false;
constexpr unsigned mirrorChecksPerPass=48;
unsigned mirrorWarmBudget=mirrorChecksPerPass;
MirrorClip nativeMirrorClip{};
WorldCamera mirrorCandidate{};
unsigned mirrorProofs=0, firstMirrorDescriptor=0, fastMirrorPasses=0;
unsigned confirmedMirrorCameras=0, mirrorSubmissions=0;
std::vector<unsigned> trackSelection;
NativeTrackDraws nativeTrackDraws;
unsigned mirrorNativeExcluded=0, longestNativeMirrorPrefix=0, mirrorsAfterLongPrefix=0;
bool gpuMirror=true, mirrorKeyHeld=false;
std::vector<std::uint64_t> staticMembership;

void QueueLog(const char* event,unsigned a,unsigned b=0,unsigned c=0){
    if(!diagnostics)return;
    char line[116];
    const int n=std::snprintf(line,sizeof(line),"%s %u %u %u\n",event,a,b,c);
    if(n>0&&static_cast<unsigned>(n)<sizeof(line))AppendLine(line,n);
}

bool AdmitPreparedGeometry() {
    try {
        staticMembership.assign((external::CrpSize()+1023)/1024,0);
        nativeTrackDraws.Resize(external::CrpSize());
        trackSelection.reserve(directory.size());
        for(const auto& address:directory){
            const auto slot=address.descriptor/16;
            if(slot/64>=staticMembership.size())return false;
            staticMembership[slot/64]|=std::uint64_t{1}<<(slot%64);
        }
        return true;
    } catch(...) {
        return false;
    }
}

const AtlasAddress* FindRange(const CrpDrawPart* part){
    const auto ptr=reinterpret_cast<std::uintptr_t>(part);
    if(archiveBase){
        if(ptr<archiveBase||ptr-archiveBase>=external::CrpSize())return nullptr;
        return FindAtlasAddress(directory,static_cast<unsigned>(ptr-archiveBase));
    }
    if(directory.empty() || (++scans&63)!=1)return nullptr;
    MEMORY_BASIC_INFORMATION info{};
    if(!VirtualQuery(part,&info,sizeof(info))||info.Type!=MEM_MAPPED)return nullptr;
    const auto base=reinterpret_cast<std::uintptr_t>(info.AllocationBase);
    if(ptr<base||ptr-base>=external::CrpSize()||!external::MappedCrpStillPresent(info.AllocationBase))return nullptr;
    const auto* address=FindAtlasAddress(directory,static_cast<unsigned>(ptr-base));
    if(!address||!external::MatchMappedCrp(info.AllocationBase))return nullptr;
    archiveBase=base;
    QueueLog("Package CRP mapping confirmed",1,address->descriptor);
    return address;
}

LiveDraw* Lookup(const CrpDrawPart* part,const void* owner){
    if(!part)return nullptr;
    const auto pointer=reinterpret_cast<std::uintptr_t>(part);
    if(archiveBase&&(pointer<archiveBase||pointer-archiveBase>=external::CrpSize()))return nullptr;
    auto key=reinterpret_cast<std::uintptr_t>(part)>>4;
    const auto slot=(key^(key>>16)^(key>>7))&(live.size()-1);
    for(unsigned j=0;j<12;++j){
        auto& entry=live[(slot+j)&(live.size()-1)];
        if(entry.part==part&&entry.owner==owner){
            if(std::memcmp(part,&entry.header,sizeof(entry.header))==0)return &entry;
        }else if(entry.part)continue;
        entry={};
        entry.part=part;
        entry.owner=owner;
        std::memcpy(&entry.header,part,sizeof(entry.header));
        entry.address=FindRange(part);
        // Negative caching starts only after activation, so the initial sampling cannot hide the track.
        if(!entry.address&&!archiveBase)entry={};
        return &entry;
    }
    return nullptr;
}

void ReadCamera(const unsigned char* context,const std::uint32_t* matrix,WorldCamera& camera){
    const auto* view=reinterpret_cast<const float*>(context+0x24);
    for(unsigned row=0;row<3;++row)
        for(unsigned col=0;col<4;++col)std::memcpy(&camera.m_Eye[row][col],matrix+col*4+row,4);
    camera.m_Mapping[0]=view[2]; camera.m_Mapping[1]=view[3];
    camera.m_Mapping[2]=view[4]; camera.m_Mapping[3]=view[7];
    camera.m_ScreenOffset[0]=view[5]; camera.m_ScreenOffset[1]=view[6];
}

float ProjectRow(const float* row,const float* v){
    return ((row[0]*v[0]+row[1]*v[1])+row[2]*v[2])+row[3];
}

bool LearnDraw(unsigned triangles,const std::uint32_t* tl,const int* order,const unsigned char* context){
    auto& entry=*probe.draw;
    const auto& address=*entry.address;
    const auto& group=atlas[address.material];
    const auto& range=group.ranges[address.range];
    if(triangles*3!=range.count||!Readable(tl,range.count*32)||!Readable(order,range.count*4))return false;
    const auto* matrix=*reinterpret_cast<const std::uint32_t* const*>(0x5dea58);
    if(!Readable(matrix,60)||!Readable(context+0x24,32))return false;
    if(!nativeMirrorView || !external::AllowMirrorProbe())return false;
    WorldCamera camera{};
    ReadCamera(context,matrix,camera);
    for(unsigned i=0;i<range.count;++i){
        if(order[i]!=static_cast<int>(i)||tl[8*i+4]!=0xffffffffu||tl[8*i+5])return false;
        const auto& packed=group.vertices[group.indices[range.first+i]];
        if(std::memcmp(packed.m_Position,probe.positions+16*probe.order[i],12)||
           std::memcmp(packed.m_Uv,tl+8*i+6,8))return false;
        for(unsigned j=0;j<3;++j)if(!(packed.m_Position[j]>=range.lower[j]&&packed.m_Position[j]<=range.upper[j]))return false;
        const float z=ProjectRow(camera.m_Eye[2],packed.m_Position);
        if(!(z>.15f))return false;
        const float inv=1/z;
        const float projected[]{ProjectRow(camera.m_Eye[0],packed.m_Position)*camera.m_Mapping[0]*inv+camera.m_ScreenOffset[0],
            ProjectRow(camera.m_Eye[1],packed.m_Position)*camera.m_Mapping[1]*inv+camera.m_ScreenOffset[1],
            (z*camera.m_Mapping[2]+camera.m_Mapping[3])*inv,inv};
        float native[4];
        std::memcpy(native,tl+8*i,16);
        for(unsigned j=0;j<4;++j)if(!(std::fabs(projected[j]-native[j])<=(j<2?.004f:.000002f)))return false;
    }
    if(nativeMirrorView && mirrorProofs<2 && range.count>=3){
        if(!mirrorProofs || std::memcmp(&mirrorCandidate,&camera,sizeof(camera))){
            mirrorCandidate=camera;
            firstMirrorDescriptor=address.descriptor;
            mirrorProofs=1;
        }else if(firstMirrorDescriptor!=address.descriptor){
            mirrorProofs=2;
        }
    }
    return true;
}

unsigned value(const unsigned char* p,unsigned off){unsigned v;std::memcpy(&v,p+off,4);return v;}

}

extern "C" {
int worldProbeDone=1;
int worldProbePending=0;
std::uintptr_t gatherResume=0x4493e6;

void ObserveGather(const unsigned char* vertices,const std::uint8_t* order,unsigned count,
                   const unsigned char* node,unsigned packedPositionBytes,const unsigned* frame){
    if(!probe.draw||!Readable(frame,17*4)||frame[1]!=0x53f223||frame[7]!=0x450cfe||frame[9]!=3||
       frame[10]!=count||frame[14]!=0x4668e6)return;
    const auto* command=reinterpret_cast<const unsigned*>(frame[16]);
    if(!Readable(command,8)||command[0]!=reinterpret_cast<unsigned>(probe.draw->part)||
       command[1]!=reinterpret_cast<unsigned>(probe.draw->owner))return;
    worldProbeDone=1;
    // The verified FullAmbient method builds LayerFullAmbient instead of
    // the diffuse stream. All other nodes and both TL witnesses must match.
    const auto& address=*probe.draw->address;
    const auto color=atlas[address.material].cutout ? 0x448c30u : 0x53f4a0u;
    const std::uintptr_t chain[]{0x449390,0x53f4a0,0x449910,color,0x53f780,0x53f4a0,0x53f620};
    for(const auto impl:chain){
        if(!Readable(node,12))return;
        const auto* table=*reinterpret_cast<const std::uintptr_t* const*>(node);
        if(!Readable(table,4)||*table!=impl)return;
        node=*reinterpret_cast<const unsigned char* const*>(node+8);
    }
    if(node)return;
    const auto& range=atlas[address.material].ranges[address.range];
    const auto records=packedPositionBytes/16;
    if(count!=range.count||!records||records>256||!Readable(vertices,records*16)||!Readable(order,count)||
       std::any_of(order,order+count,[records](auto i){return i>=records;}))return;
    probe.positions=vertices;
    probe.order=order;
    probe.corners=count;
    ++gatherMatches;
    worldProbePending=1;
}

void ObserveSubmit(unsigned triangles,const std::uint32_t* vertices,const int* order,const unsigned char* context){
    if(!worldProbePending||!probe.positions||!probe.corners||
       context!=*reinterpret_cast<const unsigned char* const*>(0x69e0d4))return;
    worldProbePending=0;
    ++submitMatches;
    LearnDraw(triangles,vertices,order,context);
}
}

namespace {
void ResolveAtlas(const NativeDrawCall& call,unsigned pass){
    probe={}; worldProbeDone=1; worldProbePending=0;
    // Admission probing still runs before binding. During a mirror pass,
    // use actual native vertices even when its initial frustum was stale.
    if(archiveBase && (!nativeMirrorView || !mirrorClipValid || mirrorProofs>=2 || !mirrorWarmBudget))return;
    if(pass!=1||reinterpret_cast<std::uintptr_t>(call.method)!=0x450ca0||!call.command||atlasFailed)return;
    const auto* part=*static_cast<const CrpDrawPart* const*>(call.command);
    auto* entry=Lookup(part,call.receiver);
    if(!entry||!entry->address)return;
    // Keep stock dispatch until both native mirror witnesses agree.
    if(nativeMirrorView&&mirrorProofs<2&&mirrorWarmBudget&&external::AllowMirrorProbe()){
        --mirrorWarmBudget;
        probe.draw=entry;
        worldProbeDone=0;
    }
    return;
}

bool gpuDisabled = false;
bool gpuAttempted = false, gpuDrawn = false;
unsigned mirrorPasses=0, mirrorCulled=0, mirrorTotal=0;
unsigned mirrorCameraRetries=0;
constexpr unsigned viewSetupRetries=5;
unsigned earlySetupRetries=0, pendingMirrorStarts=0, earlyMirrorsAfterUpdate=0;
struct MainViewUpdate {
    const unsigned char* context=nullptr;
    const unsigned char* view=nullptr;
    unsigned retries=0;
} mainViewUpdate;
unsigned pendingMainStarts=0, mainViewsAfterUpdate=0, mainOrientationRejected=0;
D3D11_RECT mirrorRect{};
unsigned gpuFrames = 0, nativeFrames = 0, gpuWaitFrames = 0;
double gpuPeriod = 0, nativePeriod = 0;
struct ViewTiming {
    std::array<double,120> elapsed{};
    unsigned used=0;
    void Add(const char* view,double ms){
        if(!(ms>0&&ms<250))return;
        elapsed[used++]=ms;
        if(used!=elapsed.size())return;
        std::sort(elapsed.begin(),elapsed.end());
        char line[140];
        const int size=std::snprintf(line,sizeof(line),"%s p50=%.2f p90=%.2f p99=%.2f max=%.2f ms\n",
            view,elapsed[59],elapsed[107],elapsed[118],elapsed.back());
        if(size>0&&static_cast<unsigned>(size)<sizeof(line))AppendLine(line,size);
        used=0;
    }
} mirrorTiming, mainTiming, nativeMirrorTiming, frameTiming[4];

double lastMainTickMs=0, precedingMirrorMs=0;
unsigned lastMainMode=0, precedingMirrorMode=0;
struct SpikeTiming {
    unsigned window=0, count=0, mirrorMode=0;
    double worst=0, mirrorMs=0;
} spikes[4];
void RecordMainCadence(unsigned mode) {
    LARGE_INTEGER tick{};
    static const double tickToMs=[](){
        LARGE_INTEGER freq{};
        return QueryPerformanceFrequency(&freq) ? 1000.0/freq.QuadPart : 0.0;
    }();
    QueryPerformanceCounter(&tick);
    const double now=tickToMs*tick.QuadPart;
    static constexpr const char* names[]{"Native frame interval","GPU main + native mirror interval",
        "GPU main + witnessed request interval","GPU main + early request interval"};
    if(lastMainTickMs>0 && lastMainMode==mode){
        const auto elapsed=now-lastMainTickMs;
        if(mode>=2 && elapsed>=250){
            char line[145];
            const auto size=std::snprintf(line,sizeof line,
                "Extended frame interval %.2f ms; preceding mirror CPU scope %.2f ms kind=%u\n",
                elapsed,precedingMirrorMs,precedingMirrorMode);
            if(size>0 && unsigned(size)<sizeof line)AppendLine(line,size);
        }
        frameTiming[mode].Add(names[mode],elapsed);
        auto& spike=spikes[mode];
        if(mode>=2 && elapsed>=30 && elapsed<250){
            ++spike.count;
            if(elapsed>spike.worst){
                spike.worst=elapsed; spike.mirrorMs=precedingMirrorMs; spike.mirrorMode=precedingMirrorMode;
            }
        }
        if(mode>=2 && elapsed>0 && elapsed<250 && ++spike.window==120){
            if(spike.count){
                char line[186];
                const int size=std::snprintf(line,sizeof(line),
                    "%s mirror request spikes >=30ms: %u; worst %.2fms; preceding mirror scope %.2fms kind=%u (1=stock,2=witnessed,3=early)\n",
                    mode==3?"Early":"Witnessed",spike.count,spike.worst,spike.mirrorMs,spike.mirrorMode);
                if(size>0&&static_cast<unsigned>(size)<sizeof(line))AppendLine(line,size);
            }
            spike={};
        }
    }
    precedingMirrorMs=0;
    precedingMirrorMode=0;
    lastMainTickMs=now;
    lastMainMode=mode;
}

bool StaticGpuOffset(std::uintptr_t offset){
    if(offset%16 || offset>=external::CrpSize())return false;
    const auto slot=offset/16;
    return slot/64<staticMembership.size()&&(staticMembership[slot/64]&(std::uint64_t{1}<<(slot%64)));
}

void PrepareNativeMirror(){
    const auto* ctx=*reinterpret_cast<const unsigned char* const*>(0x69e0d4);
    if(!Readable(ctx,0x44))return;
    const auto* view=*reinterpret_cast<const unsigned char* const*>(ctx);
    if(!Readable(view,0x224)||ViewTransformPending(view)||value(view,0x220)==1||
        value(view,0xcc)!=value(ctx,0x24))return;
    const auto* matrix=reinterpret_cast<const std::uint32_t*>(view+0x108);
    if(matrix!=*reinterpret_cast<const std::uint32_t* const*>(0x5dea58))return;
    WorldCamera camera{};
    ReadCamera(ctx,matrix,camera);
    if(nativeMirrorClip.Set(camera,mirrorRect,*reinterpret_cast<const float*>(ctx+0x24))){
        if(++mirrorPasses==1)QueueLog("Native mirror frustum enabled",mirrorRect.right-mirrorRect.left,
            mirrorRect.bottom-mirrorRect.top);
    }
}

bool CullNativeMirror(std::uintptr_t offset){
    ++mirrorTotal;
    const auto* part=FindAtlasAddress(directory,static_cast<unsigned>(offset));
    if(part&&nativeMirrorClip.Reject(atlas[part->material].ranges[part->range])){
        ++mirrorCulled;
        return true;
    }
    return false;
}

// Only reuse a verified mirror setup while the game keeps the same camera
// objects, projection and rectangle. The current pose is always read fresh.
struct MirrorSetup {
    const void* context{};
    const void* view{};
    std::uintptr_t archive{};
    D3D11_RECT rect{};
    float lens[7]{};
    bool operator==(const MirrorSetup& b) const {
        return context==b.context && view==b.view && archive==b.archive &&
            EqualRect(&rect,&b.rect) && !std::memcmp(lens,b.lens,sizeof(lens));
    }
};
MirrorSetup mirrorStart{}, mirrorVerified{};
WorldCamera mirrorStartCamera{};
unsigned mirrorSequence=0, mirrorVerifiedAt=0, mirrorVerifyStreak=0, mirrorEarlyPasses=0;
unsigned earlyRetryAt=0;
bool mirrorEarly=true, earlyKeyHeld=false;
bool mirrorStartValid=false;
bool drewEarlyMirror=false;

enum class EarlyGate {
    Mapping, Context, View, Matrix, Clip, ViewFlags, Near, DriverView, StateRead, Bias, DriverFlags, Orientation, TransformPending,
    Streak, Setup, Gap, Cooldown, Submit, Drawn, Count
};
enum class WitnessResult { NoPair, Submit, StartInvalid, Context, Projection, Pose, Orientation, Matched, Count };
EarlyGate earlyGate=EarlyGate::Mapping;
WitnessResult witnessResult=WitnessResult::NoPair;
unsigned mirrorDiagnosticScopes=0;
std::array<unsigned,static_cast<unsigned>(EarlyGate::Count)> earlyGates{};
std::array<unsigned,static_cast<unsigned>(WitnessResult::Count)> witnessResults{};
struct MirrorSubmitFailures {
    unsigned frustum=0, selection=0;
    std::array<unsigned,static_cast<unsigned>(external::SubmitFailure::RendererFailed)+1> bridge{};
} mirrorSubmitFailures[2];

template<std::size_t N>
void LogMirrorCounts(const char* label, const std::array<unsigned,N>& counts, const char* const (&names)[N]) {
    char line[384];
    int used=std::snprintf(line,sizeof(line),"%s",label);
    for(unsigned i=0;i<N;++i){
        if(used<0 || static_cast<unsigned>(used)>=sizeof(line)-1)return;
        const int n=std::snprintf(line+used,sizeof(line)-used," %s=%u",names[i],counts[i]);
        if(n<0)return;
        used+=n;
    }
    if(used>0 && static_cast<unsigned>(used)<sizeof(line)){
        line[used++]='\n';
        AppendLine(line,used);
    }
}

void LogMirrorDiagnostics(){
    static constexpr const char* gates[]{"mapping","context","view","matrix","clip","viewFlags","near",
        "driverView","stateRead","bias","driverFlags","orientation","transformPending","streak","setup","gap","cooldown","submit","drawn"};
    static constexpr const char* witnesses[]{"noPair","submit","startInvalid","context",
        "projection","pose","orientation","matched"};
    static constexpr const char* bridge[]{"none","target","context","layout","busySlot","pending","failed"};
    LogMirrorCounts("Early mirror gates",earlyGates,gates);
    LogMirrorCounts("Mirror witness results",witnessResults,witnesses);
    QueueLog("Native mirror prefix: longest / GPU passes after 512 draws",longestNativeMirrorPrefix,mirrorsAfterLongPrefix);
    QueueLog("Mirror view update: pending at first draw / early after update",pendingMirrorStarts,earlyMirrorsAfterUpdate);
    for(unsigned i=0;i<2;++i){
        const auto& failures=mirrorSubmitFailures[i];
        QueueLog(i?"Early rejected frustum / empty selection":"Witnessed rejected frustum / empty selection",
            failures.frustum,failures.selection);
        LogMirrorCounts(i?"Early bridge rejected":"Witnessed bridge rejected",failures.bridge,bridge);
    }
}

bool SubmitMirror(const WorldCamera& camera, float nearZ, bool early){
    auto& failures=mirrorSubmitFailures[early];
    MirrorClip frustum{};
    if(!frustum.Set(camera,mirrorRect,nearZ)){++failures.frustum; return false;}
    trackSelection.clear();
    for(const auto& a:directory){
        if(!StaticGpuOffset(a.descriptor)||frustum.Reject(atlas[a.material].ranges[a.range]))continue;
        if(nativeTrackDraws.Contains(a.descriptor)){++mirrorNativeExcluded;continue;}
        trackSelection.push_back(a.descriptor);
    }
    if(trackSelection.empty()){++failures.selection; return false;}
    ++mirrorSubmissions;
    constexpr unsigned mirrorCullMode=1;
    external::SubmitFailure failure{};
    if(external::GpuMirrorTrack(&camera,trackSelection.data(),static_cast<unsigned>(trackSelection.size()),mirrorCullMode,failure)!=1){
        ++failures.bridge[static_cast<unsigned>(failure)];
        return false;
    }
    gpuDrawn=true;
    ArmStaticSkip(archiveBase,external::CrpSize(),staticMembership);
    drewEarlyMirror=early;
    if(nativeTrackDraws.Count()>=512)++mirrorsAfterLongPrefix;
    if(early && ++mirrorEarlyPasses==1)QueueLog("Early mirror composited",trackSelection.size());
    if(++fastMirrorPasses==1 || fastMirrorPasses%240==0)
        QueueLog("Verified GPU mirror passes",fastMirrorPasses,trackSelection.size(),mirrorEarlyPasses);
    return true;
}

EarlyGate TryEarlyMirror(const unsigned char* ctx,const unsigned char* view,const WorldCamera& camera,float nearZ){
    if(!mirrorClipValid)return EarlyGate::Clip;
    if(!Readable(view,0x224))return EarlyGate::View;
    if(value(view,0x220)==1)return EarlyGate::ViewFlags;
    if(value(view,0xcc)!=value(ctx,0x24))return EarlyGate::Near;
    if(ViewTransformPending(view)){
        mirrorStart={ctx,view,archiveBase,mirrorRect,{}};
        return EarlyGate::TransformPending;
    }
    using external::MirrorProbeState;
    switch(external::CheckMirrorProbe()){
    case MirrorProbeState::View: return EarlyGate::DriverView;
    case MirrorProbeState::StateRead: return EarlyGate::StateRead;
    case MirrorProbeState::Bias: return EarlyGate::Bias;
    case MirrorProbeState::Flags: return EarlyGate::DriverFlags;
    case MirrorProbeState::Ready: break;
    }
    if(!MirrorClip::ProjectsUpright(camera)){
        mirrorVerifyStreak=mirrorVerifiedAt=0;
        return EarlyGate::Orientation;
    }
    mirrorStart={ctx,view,archiveBase,mirrorRect,{nearZ, camera.m_Mapping[0], camera.m_Mapping[1],
        camera.m_Mapping[2], camera.m_Mapping[3],camera.m_ScreenOffset[0],camera.m_ScreenOffset[1]}};
    mirrorStartCamera=camera;
    mirrorStartValid=true;
    if(!mirrorEarly || mirrorVerifyStreak<2)return EarlyGate::Streak;
    if(!(mirrorVerified==mirrorStart))return EarlyGate::Setup;
    if(mirrorVerifiedAt+1!=mirrorSequence)return EarlyGate::Gap;
    if(mirrorSequence<earlyRetryAt)return EarlyGate::Cooldown;
    if(SubmitMirror(camera,nearZ,true)){
        mirrorVerifiedAt=mirrorSequence;
        return EarlyGate::Drawn;
    }
    // Retry the witnessed path before trying early again after backpressure.
    earlyRetryAt=mirrorSequence+30;
    return EarlyGate::Submit;
}

EarlyGate RetryEarlyMirror(){
    const auto* ctx=*reinterpret_cast<const unsigned char* const*>(0x69e0d4);
    if(ctx!=mirrorStart.context || !Readable(ctx,0x44))return EarlyGate::Context;
    const auto* view=*reinterpret_cast<const unsigned char* const*>(ctx);
    if(view!=mirrorStart.view || !Readable(view,0x224))return EarlyGate::View;
    if(ViewTransformPending(view))return EarlyGate::TransformPending;
    const auto* matrix=reinterpret_cast<const std::uint32_t*>(view+0x108);
    if(matrix!=*reinterpret_cast<const std::uint32_t* const*>(0x5dea58))return EarlyGate::Matrix;
    D3D11_RECT clip{};
    if(!external::GetGpuTrackClip(&clip) || !EqualRect(&clip,&mirrorRect))return EarlyGate::Clip;
    WorldCamera camera{};
    ReadCamera(ctx,matrix,camera);
    return TryEarlyMirror(ctx,view,camera,*reinterpret_cast<const float*>(ctx+0x24));
}

WitnessResult VerifyMirrorStart(const unsigned char* ctx){
    if(!mirrorStartValid)return WitnessResult::StartInvalid;
    if(ctx!=mirrorStart.context)return WitnessResult::Context;
    if(std::memcmp(mirrorStartCamera.m_Mapping,mirrorCandidate.m_Mapping,sizeof(mirrorCandidate.m_Mapping)) ||
       std::memcmp(mirrorStartCamera.m_ScreenOffset,mirrorCandidate.m_ScreenOffset,sizeof(mirrorCandidate.m_ScreenOffset)))
        return WitnessResult::Projection;
    if(std::memcmp(&mirrorStartCamera,&mirrorCandidate,sizeof(mirrorCandidate)))return WitnessResult::Pose;
    mirrorVerifyStreak=(mirrorVerifiedAt+1==mirrorSequence && mirrorVerified==mirrorStart)
        ? std::min(2u,mirrorVerifyStreak+1) : 1;
    mirrorVerified=mirrorStart;
    mirrorVerifiedAt=mirrorSequence;
    return WitnessResult::Matched;
}

bool SubmitMainView(const WorldCamera& camera){
    if(!MirrorClip::ProjectsUpright(camera)){
        ++mainOrientationRejected;
        return false;
    }
    const unsigned* selected=nullptr;
    unsigned count=0;
    if(nativeTrackDraws.Count()){
        trackSelection.clear();
        for(const auto& part:directory)
            if(!nativeTrackDraws.Contains(part.descriptor))trackSelection.push_back(part.descriptor);
        if(trackSelection.empty())return false;
        selected=trackSelection.data();
        count=static_cast<unsigned>(trackSelection.size());
    }
    const int status=external::GpuTrack(&camera,selected,count);
    if(status<0){
        gpuDisabled=true;
        if(reportStatus)reportStatus(1);
        QueueLog("Package renderer failed; restored native track",0);
    }
    gpuDrawn=status==1;
    if(gpuDrawn)ArmStaticSkip(archiveBase,external::CrpSize(),staticMembership);
    if(gpuDrawn && selected)++mainViewsAfterUpdate;
    return gpuDrawn;
}

bool TryMainView(unsigned offset,bool retry){
    if(retry)--mainViewUpdate.retries;
    const auto* ctx=*reinterpret_cast<const unsigned char* const*>(0x69e0d4);
    if(!Readable(ctx,0x44) || (retry && ctx!=mainViewUpdate.context)){
        mainViewUpdate.retries=0;
        return false;
    }
    const auto* view=*reinterpret_cast<const unsigned char* const*>(ctx);
    if(!Readable(view,0x1d8) || (retry && view!=mainViewUpdate.view)){
        mainViewUpdate.retries=0;
        return false;
    }
    if(ViewTransformPending(view)){
        if(!retry){
            ++pendingMainStarts;
            mainViewUpdate={ctx,view,viewSetupRetries};
        }
        if(mainViewUpdate.retries)nativeTrackDraws.Mark(offset);
        return false;
    }
    mainViewUpdate.retries=0;
    const auto* matrix=reinterpret_cast<const std::uint32_t*>(view+0x108);
    if(matrix!=*reinterpret_cast<const std::uint32_t* const*>(0x5dea58))return false;
    WorldCamera camera{};
    ReadCamera(ctx,matrix,camera);
    return SubmitMainView(camera);
}

int measuredView=0;
bool measuredViewRead=false;
bool TryGpuTrack(const NativeDrawCall& call,unsigned pass){
    if(!archiveBase || pass!=1 ||
       reinterpret_cast<std::uintptr_t>(call.method)!=0x450ca0 || !call.command)return false;
    const void* part;
    std::memcpy(&part,call.command,sizeof(part));
    const auto address=reinterpret_cast<std::uintptr_t>(part);
    if(address<archiveBase || !StaticGpuOffset(address-archiveBase))return false;
    if(!measuredViewRead){
        measuredView=external::GpuView();
        measuredViewRead=true;
    }
    if(gpuDisabled || !measuredView)return false;
    const auto offset=static_cast<unsigned>(address-archiveBase);
    if(measuredView==1){
        if(gpuAttempted){
            if(mainViewUpdate.retries)return TryMainView(offset,true);
            return gpuDrawn;
        }
        gpuAttempted=true;
        return external::MappedCrpStillPresent(reinterpret_cast<const void*>(archiveBase)) && TryMainView(offset,false);
    }
    if(gpuAttempted){
        if(gpuDrawn)return true;
        if(!gpuMirror)return false;
        if(earlyGate==EarlyGate::TransformPending && earlySetupRetries){
            --earlySetupRetries;
            earlyGate=RetryEarlyMirror();
            if(earlyGate==EarlyGate::Drawn){++earlyMirrorsAfterUpdate; return true;}
        }
        if(mirrorProofs==2){
            mirrorProofs=3;
            ++confirmedMirrorCameras;
            const auto* ctx=*reinterpret_cast<const unsigned char* const*>(0x69e0d4);
            if(!Readable(ctx,0x44))witnessResult=WitnessResult::Context;
            else if(!MirrorClip::ProjectsUpright(mirrorCandidate)){
                witnessResult=WitnessResult::Orientation;
                mirrorVerifyStreak=mirrorVerifiedAt=0;
                nativeMirrorClip.ready=false;
                mirrorCameraRetries=0;
            }else if(!SubmitMirror(mirrorCandidate,*reinterpret_cast<const float*>(ctx+0x24),false))
                witnessResult=WitnessResult::Submit;
            else {
                witnessResult=VerifyMirrorStart(ctx);
                return true;
            }
        }
        if(!nativeMirrorClip.ready&&mirrorCameraRetries){
            --mirrorCameraRetries;
            PrepareNativeMirror();
        }
        if(CullNativeMirror(offset))return true;
        nativeTrackDraws.Mark(offset);
        return false;
    }
    earlyGate=EarlyGate::Mapping;
    if(!external::MappedCrpStillPresent(reinterpret_cast<const void*>(archiveBase)))return false;
    const auto* ctx=*reinterpret_cast<const unsigned char* const*>(0x69e0d4);
    earlyGate=EarlyGate::Context;
    if(!Readable(ctx,0x44))return false;
    const auto* view=*reinterpret_cast<const unsigned char* const*>(ctx);
    earlyGate=EarlyGate::View;
    if(!Readable(view,0x148))return false;
    const auto* matrix=reinterpret_cast<const std::uint32_t*>(view+0x108);
    earlyGate=EarlyGate::Matrix;
    if(matrix!=*reinterpret_cast<const std::uint32_t* const*>(0x5dea58))return false;
    gpuAttempted=true;
    WorldCamera camera{};
    ReadCamera(ctx,matrix,camera);
    nativeMirrorView=true;
    ++mirrorSequence;
    mirrorClipValid=gpuMirror&&external::GetGpuTrackClip(&mirrorRect);
    mirrorCameraRetries=mirrorClipValid?viewSetupRetries:0;
    const float nearZ=*reinterpret_cast<const float*>(ctx+0x24);
    earlyGate=TryEarlyMirror(ctx,view,camera,nearZ);
    if(earlyGate==EarlyGate::Drawn)return true;
    if(earlyGate==EarlyGate::TransformPending){
        ++pendingMirrorStarts;
        earlySetupRetries=viewSetupRetries;
    }
    // This draw goes through stock and must not be composited a second time.
    if(gpuMirror)nativeTrackDraws.Mark(offset);
    return false;
}

void RecordGpuSample(const NativeQueueSample& sample){
    const bool active=archiveBase&&!gpuDisabled;
    if(diagnostics&&active&&sample.crp[0]){
        if(measuredView==2){
            if(gpuDrawn)mirrorTiming.Add("GPU mirror queue scope",sample.queueMs);
            else nativeMirrorTiming.Add("Fallback/native mirror queue scope",sample.queueMs);
        }else if(gpuDrawn)mainTiming.Add("GPU main queue scope",sample.queueMs);
    }
    if(diagnostics&&archiveBase&&sample.crp[0]){
        if(measuredView==2){
            precedingMirrorMs+=sample.queueMs;
            precedingMirrorMode=gpuDrawn?(drewEarlyMirror?3u:2u):1u;
            if(active && gpuMirror){
                longestNativeMirrorPrefix=std::max(longestNativeMirrorPrefix,nativeTrackDraws.Count());
                if(mirrorEarly){
                    auto& count=earlyGates[static_cast<unsigned>(earlyGate)];
                    if(earlyGate==EarlyGate::Orientation && count<8)
                        QueueLog("First-draw mirror orientation rejected",mirrorSequence);
                    ++count;
                }
                if(witnessResult==WitnessResult::Orientation && witnessResults[static_cast<unsigned>(witnessResult)]<8)
                    QueueLog("Witnessed mirror orientation rejected",mirrorSequence);
                if(!drewEarlyMirror)++witnessResults[static_cast<unsigned>(witnessResult)];
                if(++mirrorDiagnosticScopes==120){
                    LogMirrorDiagnostics();
                    mirrorDiagnosticScopes=0;
                }
            }
        }
        if(measuredView==1)RecordMainCadence(gpuDrawn ? (gpuMirror?(mirrorEarly?3u:2u):1u) : 0u);
        if(gpuDrawn){
            if(!gpuFrames)QueueLog("GPU frame composited; native static blocks skipped",sample.skipped);
            if(sample.framePeriodMs>0&&sample.framePeriodMs<250){++gpuFrames;gpuPeriod+=sample.framePeriodMs;}
        }else if(active&&!nativeMirrorView){
            if(++gpuWaitFrames==120)QueueLog("Package renderer still pending; native track active",gpuAttempted?1:0);
        }else if(!nativeMirrorView&&sample.framePeriodMs>0&&sample.framePeriodMs<250){
            ++nativeFrames;nativePeriod+=sample.framePeriodMs;
        }
        if(frameNumber%120==0)
            QueueLog("GPU stats: rendered / skipped now / mean frame us",gpuFrames,sample.skipped,
                gpuFrames?static_cast<unsigned>(1000*gpuPeriod/gpuFrames):0);
        if(frameNumber%120==0&&(pendingMainStarts||mainOrientationRejected))
            QueueLog("Main view: pending at first draw / GPU after update / orientation rejected",
                pendingMainStarts,mainViewsAfterUpdate,mainOrientationRejected);
        if(frameNumber%120==0&&nativeFrames)
            QueueLog("Native stats: frames / mean frame us",nativeFrames,static_cast<unsigned>(1000*nativePeriod/nativeFrames));
        if(frameNumber%120==0&&mirrorTotal)
            QueueLog("Native mirror: clipped passes / rejected blocks / total blocks",mirrorPasses,mirrorCulled,mirrorTotal);
        if(frameNumber%120==0&&mirrorTotal){
            QueueLog("Mirror cameras / submissions / GPU passes",confirmedMirrorCameras,mirrorSubmissions,fastMirrorPasses);
            QueueLog("Mirror duplicate descriptors excluded",mirrorNativeExcluded);
        }
    }
    const bool mirrorKey=(GetAsyncKeyState(VK_CONTROL)&0x8000)&&(GetAsyncKeyState(VK_F9)&0x8000);
    if(mirrorKey&&!mirrorKeyHeld&&active){
        DWORD foreground=0;
        GetWindowThreadProcessId(GetForegroundWindow(),&foreground);
        if(foreground==GetCurrentProcessId()){
            gpuMirror=!gpuMirror;
            lastMainTickMs=0;
            QueueLog(gpuMirror?"GPU mirror requested":"Unmodified native mirror requested",0);
        }
    }
    mirrorKeyHeld=mirrorKey;
    const bool earlyKey=(GetAsyncKeyState(VK_CONTROL)&0x8000)&&(GetAsyncKeyState(VK_F8)&0x8000);
    if(earlyKey&&!earlyKeyHeld&&active&&gpuMirror){
        DWORD foreground=0;
        GetWindowThreadProcessId(GetForegroundWindow(),&foreground);
        if(foreground==GetCurrentProcessId()){
            mirrorEarly=!mirrorEarly;
            lastMainTickMs=0;
            QueueLog(mirrorEarly?"Early GPU mirror requested":"Witnessed GPU mirror requested",mirrorEarlyPasses);
        }
    }
    earlyKeyHeld=earlyKey;
    gpuAttempted=false;
    gpuDrawn=false;
    mainViewUpdate={};
    nativeMirrorView=false;
    mirrorClipValid=false;
    earlySetupRetries=0;
    mirrorProofs=0;
    nativeTrackDraws.Clear();
    mirrorStartValid=false;
    drewEarlyMirror=false;
    earlyGate=EarlyGate::Mapping;
    witnessResult=WitnessResult::NoPair;
    measuredView=0;
    measuredViewRead=false;
    nativeMirrorClip.ready=false;
    if(!active || !gpuMirror){
        mirrorVerifyStreak=0;
        mirrorVerifiedAt=0;
        if(!archiveBase)gpuWaitFrames=0;
    }
}

void ResetMapping() {
    archiveBase=0;
    probe={};
    worldProbeDone=1;
    worldProbePending=0;
    live.fill({});
    mirrorStart=mirrorVerified={};
    mirrorVerifyStreak=mirrorVerifiedAt=earlyRetryAt=mirrorSequence=0;
    mirrorProofs=firstMirrorDescriptor=0;
    nativeMirrorClip={};
    nativeTrackDraws.Clear();
    gpuDisabled=false;
    gpuFrames=nativeFrames=gpuWaitFrames=0;
    gpuPeriod=nativePeriod=0;
    lastMainTickMs=precedingMirrorMs=0;
    precedingMirrorMode=0;
    frameTiming[0]=frameTiming[1]=frameTiming[2]=frameTiming[3]={};
    for(auto& spike:spikes)spike={};
}

void RecordAtlasSample(const NativeQueueSample& sample){
    ++frameNumber;
    mirrorWarmBudget=mirrorChecksPerPass;
    if(frameNumber%128==0&&!directory.empty())QueueLog("atlas warm checks",scans,gatherMatches,submitMatches);
    RecordGpuSample(sample);
    if(archiveBase&&!external::MappedCrpStillPresent(reinterpret_cast<const void*>(archiveBase)))
        ResetMapping();
    switch(external::PollPackage(atlas,directory)){
    case external::PackageUpdate::None:
        break;
    case external::PackageUpdate::Cleared:
        if(archiveBase)ResetMapping();
        atlas.clear();
        directory.clear();
        staticMembership.clear();
        atlasFailed=false;
        QueueLog("Package released",0);
        break;
    case external::PackageUpdate::Ready:
        atlasFailed=!AdmitPreparedGeometry();
        if(atlasFailed) {
            directory.clear();
            atlas.clear();
        }
        if(atlasFailed&&reportStatus)reportStatus(2);
        QueueLog(atlasFailed?"Package geometry rejected":"Package geometry and textures ready",
            directory.size(),atlas.size());
        break;
    case external::PackageUpdate::Unsupported:
        if(reportStatus)reportStatus(3);
        QueueLog("Package unsupported; using native rendering",0);
        break;
    }
}
}
namespace {
struct Site{
    DWORD rva;
    const unsigned char *before,*stock,*after;
};
bool VerifySites(unsigned char* exe) {
    if(reinterpret_cast<std::uintptr_t>(exe)!=0x400000||
       !IsProcessorFeaturePresent(PF_XMMI64_INSTRUCTIONS_AVAILABLE))return false;
    const auto* dos=reinterpret_cast<const IMAGE_DOS_HEADER*>(exe);
    if(dos->e_magic!=IMAGE_DOS_SIGNATURE||dos->e_lfanew<64||dos->e_lfanew>4096)return false;
    const auto* pe=reinterpret_cast<const IMAGE_NT_HEADERS32*>(exe+dos->e_lfanew);
    if(pe->Signature!=IMAGE_NT_SIGNATURE||pe->FileHeader.Machine!=IMAGE_FILE_MACHINE_I386||
       pe->FileHeader.TimeDateStamp!=gameTimestamp||pe->OptionalHeader.SizeOfImage!=gameImageSize)return false;
    const Site sites[]{
        {gatherRva,gatherBefore,gatherStock,gatherAfter},
        {submitRva,submitBefore,submitStock,submitAfter}
    };
    for(const auto& s:sites) {
        auto* p=exe+s.rva;
        if(std::memcmp(p-16,s.before,16)||std::memcmp(p,s.stock,6)||std::memcmp(p+6,s.after,16))return false;
    }
    return true;
}
}

extern "C" int InstallPackageRenderer(int diagnose,void (*status)(int)) noexcept {
    try {
        external::BeginPackageRendering();
        auto* exe = reinterpret_cast<unsigned char*>(GetModuleHandleW(nullptr));
        if (!VerifySites(exe) || !InstallNativeQueue(exe,ResolveAtlas,RecordAtlasSample,TryGpuTrack,diagnose!=0))
            return 0;
        diagnostics=diagnose!=0;
        reportStatus=status;
        if(diagnostics)external::StartFrameDiagnostics(AppendLine);
        QueueLog("Integrated package renderer ready",1);
        return 1;
    } catch (...) {
        return 0;
    }
}
