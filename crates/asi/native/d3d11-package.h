#pragma once

#include "package-scene.h"
#include <memory>

namespace external {
struct D3DScene;
std::shared_ptr<D3DScene> UploadPackage(ID3D11Device*, const std::vector<AtlasMaterial>&,
    const std::vector<AtlasAddress>&, const wchar_t* fsh);
bool DrawPackage(D3DScene&, ID3D11DeviceContext*, ID3D11RenderTargetView*, ID3D11DepthStencilView*,
    const D3D11_RECT&, const dx11z::WorldCamera&, unsigned logicalW, unsigned logicalH,
    unsigned width, unsigned height, bool mirror, const unsigned* selected, unsigned count, unsigned cull);
}
