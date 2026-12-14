#pragma once

#include "world-atlas.h"
#include <span>

namespace external {
inline constexpr std::size_t MaxPackageGeometryBytes=256u*1024*1024;
inline constexpr std::size_t SamplerMarkerBytes=85;
bool MatchesDiffuseMarker(std::span<const unsigned char> marker, const std::array<unsigned char,32>& digest);
bool MatchesSamplerMarker(std::span<const unsigned char> marker, const std::array<unsigned char,32>& digest);
bool ReadPackageGeometry(std::span<const unsigned char> crp, std::vector<AtlasMaterial>& result,
                         bool materialAddressing=false, bool bakedDiffuse=false);
}
