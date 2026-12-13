#pragma once

#include "world-atlas.h"
#include <span>

namespace external {
bool ReadPackageGeometry(std::span<const unsigned char> crp, std::vector<AtlasMaterial>& result);
}
