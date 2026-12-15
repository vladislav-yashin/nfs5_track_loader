#pragma once

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <array>
#include <cstring>
#include "world-types.h"

using NativeDraw = void(__attribute__((thiscall)) *)(void*, unsigned, const void*);
struct NativeDrawCall {
    NativeDraw method;
    void* receiver;
    unsigned id;
    const void* command;
};

using ResolveNativeDraw = void(*)(const NativeDrawCall&, unsigned);
struct NativeQueueSample {
    std::array<unsigned,3> calls{},crp{};
    unsigned skipped=0;
    double queueMs=0;
    double framePeriodMs=0;
};
using NativeQueueObserver = void(*)(const NativeQueueSample&);
using SkipNativeDraw = bool(*)(const NativeDrawCall&,unsigned);
// After successful composition only, for the remainder of this outer queue.
void ArmStaticSkip(std::uintptr_t base,unsigned bytes,const std::vector<std::uint64_t>& membership);
bool InstallNativeQueue(unsigned char*, ResolveNativeDraw, NativeQueueObserver, SkipNativeDraw, bool timing);
