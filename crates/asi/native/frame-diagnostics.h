#pragma once
#include <windows.h>
#include <cstdint>

namespace external {
using FrameLog = void(*)(const char*,unsigned);
void StartFrameDiagnostics(FrameLog);
std::int64_t FrameTick();
double FrameMillis(std::int64_t ticks);
bool TraceFramePerformance();
void FrameDiagnosticsNote(const char*);
void TracePresent(double elapsed);
void TraceSubmission(bool mirror, double driverFlush, double stateAndDraw);
void TracePackageDraw(bool mirror, double selection, double mapping, double commands);
void TraceGpuDraw(bool mirror, double elapsed, double readbackDelay,
    std::uint64_t used, std::uint64_t budget, std::uint64_t sharedUsed, std::uint64_t sharedBudget);
}
