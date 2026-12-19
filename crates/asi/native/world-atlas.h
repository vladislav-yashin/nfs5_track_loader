#pragma once

#include "world-types.h"
#include <array>
#include <algorithm>
#include <cstring>
#include <cmath>
#include <istream>
#include <string_view>

struct AtlasRange {
    unsigned article, draw, descriptor, first, count;
    float lower[3], upper[3];
};
static_assert(sizeof(AtlasRange)==44);

struct AtlasMaterial {
    unsigned material;
    char texture[4];
    bool cutout{};
    bool clampU{}, clampV{}; // Default: legacy repeat on both axes.
    std::vector<dx11z::WorldAtlasVertex> vertices;
    std::vector<std::uint32_t> diffuse; // Optional package-only RGBA; never changes the legacy atlas ABI.
    std::vector<std::uint16_t> indices;
    std::vector<AtlasRange> ranges;
};

struct AtlasAddress { unsigned descriptor, material, range; };

inline bool BuildAtlasDirectory(const std::vector<AtlasMaterial>& atlas,std::vector<AtlasAddress>& result,std::size_t crpSize){
    std::vector<AtlasAddress> sorted;

    for(unsigned i=0;i<atlas.size();++i){
        const auto& ranges=atlas[i].ranges;
        for(unsigned j=0;j<ranges.size();++j){
            const unsigned offset=ranges[j].descriptor;
            if(offset<16||offset%16||offset>=crpSize)return false;
            sorted.push_back({offset,i,j});
        }
    }
    std::sort(sorted.begin(),sorted.end(),[](const auto& a,const auto& b){return a.descriptor<b.descriptor;});
    if(sorted.empty()||std::adjacent_find(sorted.begin(),sorted.end(),[](const auto& a,const auto& b){
        return a.descriptor==b.descriptor;
    })!=sorted.end())return false;
    result=std::move(sorted);
    return true;
}

inline const AtlasAddress* FindAtlasAddress(const std::vector<AtlasAddress>& addresses,unsigned offset){
    const auto it=std::lower_bound(addresses.begin(),addresses.end(),offset,
        [](const auto& match,unsigned key){return match.descriptor<key;});
    return it!=addresses.end()&&it->descriptor==offset?&*it:nullptr;
}
