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
bool InstallNativeQueue(unsigned char*, ResolveNativeDraw, NativeQueueObserver, SkipNativeDraw);
