#pragma once

#include <cstdint>
#include <cstring>

// The supported game's view refresh routine compares current and applied
// revisions before recomputing the camera matrix at view + 0x108.
inline bool ViewTransformPending(const unsigned char* view) {
    auto revision=[view](unsigned offset) {
        std::uint32_t result;
        std::memcpy(&result,view+offset,sizeof(result));
        return result;
    };
    return revision(0x10)!=revision(0x14) || revision(0x6c)!=revision(0x70) ||
        revision(0x1d0)!=revision(0x1d4);
}
