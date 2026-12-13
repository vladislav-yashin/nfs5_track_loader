// Standalone x86 test: exercise the real assembly detours against synthetic
// draw commands. Nothing is installed and no game code is executed.
#include "../native/native-queue.cpp"
#include <algorithm>
#include <cassert>
#include <cstdio>

extern "C" {
void ObserveGatherHook(){}
void ObserveSubmitHook(){}
alignas(16) unsigned char beforeFx[512]{},afterFx[512]{};
unsigned beforeRegs[9]{},afterRegs[9]{},stockInvoked{};
void Exercise(void* receiver,const void* command,unsigned pass);
void TestResume();
void StockDraw();
void TimedDraw(void* receiver,const void* command);
void TimedResume();
}

asm(R"(
.intel_syntax noprefix
.macro snapshot regs, fx
    fxsave [\fx]
    pushfd
    pushad
    cld
    mov esi,esp
    lea edi,[\regs]
    mov ecx,9
    rep movsd
    popad
    popfd
.endm
_Exercise:
    push ebp
    push ebx
    push edi
    push esi
    mov ecx,[esp+20]
    mov edx,[ecx]
    mov eax,0x32
    mov ebx,0x93
    mov edi,0x13
    mov esi,0x29
    pcmpeqd xmm2,xmm2
    fld1
    cmp dword ptr [esp+28],2
    ja 3f
    je 2f
    snapshot _beforeRegs,_beforeFx
    push dword ptr [esp+24]
    push edi
    jmp _FirstDrawHook
2:
    snapshot _beforeRegs,_beforeFx
    push dword ptr [esp+24]
    jmp _SecondDrawHook
3:
    snapshot _beforeRegs,_beforeFx
    push dword ptr [esp+24]
    jmp _ThirdDrawHook
_StockDraw:
    mov dword ptr [_stockInvoked],1
    ret 8
_TestResume:
    snapshot _afterRegs,_afterFx
    fstp st(0)
    pop esi
    pop edi
    pop ebx
    pop ebp
    ret
_TimedDraw:
    mov ecx,[esp+4]
    push dword ptr [esp+8]
    push 0x13
    jmp _FirstDrawHook
_TimedResume:
    ret
.att_syntax prefix
)");

namespace {
unsigned callbacks=0,resolved=0,observed=0,lastPass=0;
NativeQueueSample report;
std::uintptr_t vtable[]{0,0,0x450ca0};
auto* receiver=vtable;
const void* expectedCommand{};
constexpr unsigned base=0x10000000;
constexpr unsigned size=2048;
const std::vector<std::uint64_t> membership{2,1ull<<63}; // offsets 16 and 2032

bool Skip(const NativeDrawCall& draw,unsigned pass) {
    ++callbacks;
    lastPass=pass;
    assert(draw.receiver==&receiver && draw.command==expectedCommand && draw.id==0x13);
    return reinterpret_cast<std::uintptr_t>(draw.method)==0x450ca0;
}

void Check(unsigned offset,bool fast,unsigned pass=1,bool stock=false,bool missing=false) {
    const auto descriptor=base+offset;
    expectedCommand=missing?nullptr:&descriptor;
    const auto hits=nativeFastHits,before=callbacks;
    stockInvoked=0;
    Exercise(&receiver,expectedCommand,pass);
    assert(stockInvoked==unsigned(stock));
    assert(!std::memcmp(beforeRegs,afterRegs,sizeof beforeRegs));
    assert(!std::memcmp(beforeFx,afterFx,sizeof beforeFx));
    assert(nativeFastHits==hits+fast);
    if (scopeDepth==1 && renderThread.load()==GetCurrentThreadId()) {
        assert(callbacks==before+!fast);
        if (!fast) assert(pass==lastPass);
    }
}

double Measure(bool fast) {
    constexpr unsigned draws=69000;
    const unsigned descriptor=base+16;
    expectedCommand=&descriptor;
    LARGE_INTEGER hz{};
    QueryPerformanceFrequency(&hz);
    double times[7];
    for (auto& time : times) {
        BeginNativeQueue();
        if (fast) ArmStaticSkip(base,size,membership);
        LARGE_INTEGER start{},end{};
        QueryPerformanceCounter(&start);
        for (unsigned i=0;i<draws;++i) TimedDraw(&receiver,&descriptor);
        QueryPerformanceCounter(&end);
        assert(nativeFastHits==(fast?draws:0));
        EndNativeQueue();
        assert(report.calls[0]==draws && report.crp[0]==draws && report.skipped==draws);
        time=1000.0*(end.QuadPart-start.QuadPart)/hz.QuadPart;
    }
    std::sort(std::begin(times),std::end(times));
    return times[3];
}
}

int main() {
    resolveDraw=[](const NativeDrawCall&,unsigned){++resolved;};
    observeQueue=[](const NativeQueueSample& sample){report=sample;++observed;};
    skipDraw=Skip;
    nativeFirstResume=nativeSecondResume=nativeThirdResume=reinterpret_cast<std::uintptr_t>(TestResume);
    BeginNativeQueue();
    Check(16,false); // no successful submission yet
    ArmStaticSkip(base,size+1,membership);
    Check(16,false); // bitmap too short
    ArmStaticSkip(base,size,membership);
    Check(16,true);
    Check(size-16,true);
    Check(size,false);
    Check(0u-16,false);
    Check(17,false);
    Check(32,false);
    Check(16,false,1,false,true);
    Check(16,false,2);
    Check(16,false,3);
    const auto owner=nativeFastTeb.exchange(1);
    Check(16,false); // foreign TEB
    nativeFastTeb.store(owner);
    vtable[2]=reinterpret_cast<std::uintptr_t>(StockDraw);
    Check(16,false,1,true);
    assert(resolved==1);
    BeginNativeQueue();
    assert(!nativeFastTeb.load());
    ArmStaticSkip(base,size,membership);
    Check(16,false,1,true);
    EndNativeQueue();
    vtable[2]=0x450ca0;
    Check(16,false);
    EndNativeQueue();
    assert(!nativeFastTeb.load() && observed==1 && report.skipped==13);
    assert(report.calls[0]==12 && report.crp[0]==11 && report.calls[1]==1 && report.calls[2]==1);
    nativeFirstResume=reinterpret_cast<std::uintptr_t>(TimedResume);
    const double routed=Measure(false),fast=Measure(true);
    std::printf("x86 queue checks passed. Median CPU for 69000 synthetic skips: routed %.3f ms, armed %.3f ms.\n",routed,fast);
}
