#pragma once

#include "world-atlas.h"
#include <span>

namespace external {
inline constexpr std::size_t MaxPackageGeometryBytes=256u*1024*1024;
bool ReadPackageGeometry(std::span<const unsigned char> crp, std::vector<AtlasMaterial>& result);
}
