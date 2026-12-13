#pragma once

#include <algorithm>
#include <cstddef>
#include <vector>

// Only descriptors already validated against this CRP enter the native draw prefix.
class NativeTrackDraws {
    std::vector<bool> drawn;
    unsigned calls=0;

public:
    void Resize(std::size_t crpSize) { drawn.assign((crpSize+15)/16,false); calls=0; }
    void Mark(std::size_t offset) { drawn[offset/16]=true; ++calls; }
    bool Contains(std::size_t offset) const { return drawn[offset/16]; }
    unsigned Count() const { return calls; }

    void Clear() {
        if(calls)std::fill(drawn.begin(),drawn.end(),false);
        calls=0;
    }
};
