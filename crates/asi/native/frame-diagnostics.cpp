#include "frame-diagnostics.h"
#include <algorithm>
#include <array>
#include <cstdio>
#include <cstring>

namespace external {
namespace {
FrameLog logLine{};
struct Phase {
    std::array<double,120> values{};
    unsigned used{};
    void Add(const char* label,double ms) {
        if (!logLine || ms<0) return;
        values[used++]=ms;
        if (used!=values.size()) return;
        std::sort(values.begin(),values.end());
        char output[170];
        const auto n=std::snprintf(output,sizeof output,"%s p50=%.2f p90=%.2f p99=%.2f max=%.2f ms\n",
            label,values[59],values[107],values[118],values.back());
        if (n>0 && unsigned(n)<sizeof output) logLine(output,n);
        used=0;
    }
};
Phase present, flush[2], submit[2], select[2], map[2], commands[2];
unsigned slowPasses[2]{},slowPresent{};
}

void StartFrameDiagnostics(FrameLog log) { logLine=log; }
bool TraceFramePerformance() { return logLine!=nullptr; }
void FrameDiagnosticsNote(const char* line) {
    if (logLine) logLine(line,std::strlen(line));
}
std::int64_t FrameTick() {
    LARGE_INTEGER tick{};
    QueryPerformanceCounter(&tick);
    return tick.QuadPart;
}
double FrameMillis(std::int64_t ticks) {
    static const double milliseconds=[]{
        LARGE_INTEGER frequency{};
        return QueryPerformanceFrequency(&frequency)?1000.0/frequency.QuadPart:0.0;
    }();
    return milliseconds*ticks;
}

void TracePresent(double elapsed) {
    present.Add("DXGI Present CPU",elapsed);
    if (!logLine || elapsed<20 || (++slowPresent>20 && slowPresent%20)) return;
    char output[100];
    const auto n=std::snprintf(output,sizeof output,"Slow DXGI Present CPU %.2f ms\n",elapsed);
    if (n>0 && unsigned(n)<sizeof output) logLine(output,n);
}

void TraceSubmission(bool mirror,double driverFlush,double stateAndDraw) {
    flush[mirror].Add(mirror?"Mirror stock flush CPU":"Main stock flush CPU",driverFlush);
    submit[mirror].Add(mirror?"Mirror accelerated submission CPU":"Main accelerated submission CPU",stateAndDraw);
}

void TracePackageDraw(bool mirror,double selection,double mapping,double issue) {
    select[mirror].Add(mirror?"Mirror index preparation CPU":"Main index preparation CPU",selection);
    map[mirror].Add(mirror?"Mirror buffer Map CPU":"Main buffer Map CPU",mapping);
    commands[mirror].Add(mirror?"Mirror draw calls CPU":"Main draw calls CPU",issue);
    if (!logLine || selection+mapping+issue<16 || (++slowPasses[mirror]>20 && slowPasses[mirror]%20)) return;
    char output[145];
    const auto n=std::snprintf(output,sizeof output,"Slow %s draw preparation %.2f buffer Map %.2f draw calls %.2f ms\n",
        mirror?"mirror":"main",selection,mapping,issue);
    if (n>0 && unsigned(n)<sizeof output) logLine(output,n);
}

void TraceGpuDraw(bool mirror,double elapsed,double delay,std::uint64_t used,std::uint64_t budget,
    std::uint64_t sharedUsed,std::uint64_t sharedBudget) {
    if (!logLine) return;
    constexpr std::uint64_t mib=1024u*1024u;
    char output[183];
    const auto n=std::snprintf(output,sizeof output,
        "%s GPU draw %.2f ms, query observed after %.2f ms; local %llu/%llu MiB; shared %llu/%llu MiB\n",
        mirror?"Mirror":"Main",elapsed,delay,static_cast<unsigned long long>(used/mib),
        static_cast<unsigned long long>(budget/mib),static_cast<unsigned long long>(sharedUsed/mib),
        static_cast<unsigned long long>(sharedBudget/mib));
    if (n>0 && unsigned(n)<sizeof output) logLine(output,n);
}
}
