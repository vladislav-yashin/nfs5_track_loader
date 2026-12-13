#include "native-batch.h"
#include <atomic>
#include <cstdint>
#include "sites.h"

namespace {

ResolveNativeDraw resolveDraw=nullptr;
NativeQueueObserver observeQueue=nullptr;
SkipNativeDraw skipDraw=nullptr;

NativeQueueSample sample{};
LARGE_INTEGER beginTick{},lastTick{};
double tickToMs=0;
std::atomic<DWORD> renderThread{0};
unsigned scopeDepth=0;
constexpr std::uintptr_t gameBase=0x400000;
}

extern "C" {
std::uintptr_t nativeRaceRender=0x467290;
std::uintptr_t nativeFirstResume=0x4668e6;
std::uintptr_t nativeSecondResume=0x4666e9;
std::uintptr_t nativeThirdResume=0x46672e;

void RaceQueueHook();
void FirstDrawHook();
void SecondDrawHook();
void ThirdDrawHook();
void ObserveGatherHook();
void ObserveSubmitHook();

void BeginNativeQueue(){
    if(!resolveDraw)return;
    const auto thread=GetCurrentThreadId();
    DWORD owner=0;
    if(!renderThread.compare_exchange_strong(owner,thread,std::memory_order_relaxed)&&owner!=thread)return;
    if(!scopeDepth){
        if(observeQueue){
            sample={};
            QueryPerformanceCounter(&beginTick);
            if(lastTick.QuadPart)sample.framePeriodMs=(beginTick.QuadPart-lastTick.QuadPart)*tickToMs;
            lastTick=beginTick;
        }
    }
    ++scopeDepth;
}

void EndNativeQueue(){
    if(renderThread.load(std::memory_order_relaxed)!=GetCurrentThreadId()||!scopeDepth)return;
    if(--scopeDepth==0&&observeQueue){
        LARGE_INTEGER end{};
        QueryPerformanceCounter(&end);
        sample.queueMs=(end.QuadPart-beginTick.QuadPart)*tickToMs;
        observeQueue(sample);
    }
}

int RouteNativeDraw(NativeDraw method,void* receiver,unsigned id,const void* command,unsigned pass){
    if(renderThread.load(std::memory_order_relaxed)!=GetCurrentThreadId()||!scopeDepth)return 0;
    if(observeQueue&&scopeDepth==1&&pass>=1&&pass<=3){
        ++sample.calls[pass-1];
        if(reinterpret_cast<std::uintptr_t>(method)==0x450ca0)++sample.crp[pass-1];
    }
    const NativeDrawCall native{method,receiver,id,command};
    if(scopeDepth==1&&skipDraw&&skipDraw(native,pass)){
        if(observeQueue)++sample.skipped;
        return 1;
    }
    if(scopeDepth==1)resolveDraw(native,pass);
    return 0;
}
}

bool InstallNativeQueue(unsigned char* exe,ResolveNativeDraw resolver,NativeQueueObserver observer,SkipNativeDraw skip){
    if(reinterpret_cast<std::uintptr_t>(exe)!=gameBase||!resolver||resolveDraw||
       !IsProcessorFeaturePresent(PF_XMMI64_INSTRUCTIONS_AVAILABLE))return false;

    struct Site {
        std::uintptr_t address;
        unsigned char opcode,length;
        std::array<unsigned char,6> stock;
        void (*hook)();
    };
    const Site sites[]{
        {gameBase+gatherRva,0xe9,6,std::to_array(gatherStock),ObserveGatherHook},
        {gameBase+submitRva,0xe8,6,std::to_array(submitStock),ObserveSubmitHook},
        {0x468b5f,0xe8,5,{0xe8,0x2c,0xe7,0xff,0xff},RaceQueueHook},
        {0x4668e1,0xe9,5,{0x8b,0x11,0xff,0x52,0x08},FirstDrawHook},
        {0x4666e3,0xe9,6,{0x8b,0x11,0x57,0xff,0x52,0x08},SecondDrawHook},
        {0x466728,0xe9,6,{0x8b,0x11,0x57,0xff,0x52,0x08},ThirdDrawHook},
    };
    for(const auto& site:sites){
        if(std::memcmp(exe+site.address-gameBase,site.stock.data(),site.length))return false;
    }

    // The inner hooks share a page. Restore page protections in reverse write order.
    std::array<DWORD,std::size(sites)> protections{};
    DWORD ignored;
    const auto restore=[&](unsigned n){
        while(n){
            const auto& site=sites[--n];
            VirtualProtect(exe+site.address-gameBase,site.length,protections[n],&ignored);
        }
    };
    for(unsigned i=0;i<std::size(sites);++i){
        const auto& site=sites[i];
        if(!VirtualProtect(exe+site.address-gameBase,site.length,PAGE_EXECUTE_READWRITE,&protections[i])){
            restore(i);
            return false;
        }
    }
    bool written=true;
    for(const auto& site:sites){
        auto* address=exe+site.address-gameBase;
        unsigned char patch[]{site.opcode,0,0,0,0,0x90};
        const auto relative=static_cast<std::uint32_t>(reinterpret_cast<std::uintptr_t>(site.hook)-site.address-5);
        std::memcpy(patch+1,&relative,4);
        std::memcpy(address,patch,site.length);
        written=FlushInstructionCache(GetCurrentProcess(),address,site.length)&&written;
    }
    if(!written){
        for(const auto& site:sites){
            auto* address=exe+site.address-gameBase;
            std::memcpy(address,site.stock.data(),site.length);
            FlushInstructionCache(GetCurrentProcess(),address,site.length);
        }
    }
    restore(static_cast<unsigned>(std::size(sites)));
    if(!written)return false;
    resolveDraw=resolver;
    skipDraw=skip;
    if(observer){
        LARGE_INTEGER frequency{};
        if(QueryPerformanceFrequency(&frequency)&&frequency.QuadPart>0){
            tickToMs=1000.0/frequency.QuadPart;
            observeQueue=observer;
        }
    }
    return true;
}
