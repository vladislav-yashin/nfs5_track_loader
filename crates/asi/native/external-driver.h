#pragma once
#include "world-types.h"
#include <string>
#include <array>
#include "package-scene.h"

namespace external {
void BeginPackageRendering();
enum class PackageUpdate { None, Cleared, Ready, Unsupported };
PackageUpdate PollPackage(std::vector<AtlasMaterial>&, std::vector<AtlasAddress>&);
PackageUpdate PollPackageForDevice(ID3D11Device*, std::vector<AtlasMaterial>&, std::vector<AtlasAddress>&);
std::size_t CrpSize();
bool MatchMappedCrp(const void* allocation);
bool MappedCrpStillPresent(const void* allocation);
enum class MirrorProbeState { Ready, View, StateRead, Bias, Flags };
MirrorProbeState CheckMirrorProbe();
bool AllowMirrorProbe();
enum class SubmitFailure { None, Target, Context, BridgeLayout, BusySlot, RendererPending, RendererFailed };
int WINAPI GpuTrack(const dx11z::WorldCamera* camera,const unsigned* selected,unsigned count);
int WINAPI GpuView();
int WINAPI GpuMirrorTrack(const dx11z::WorldCamera* camera,const unsigned* selected,unsigned count,unsigned cull,
    SubmitFailure& failure);
int WINAPI GetGpuTrackClip(D3D11_RECT* out);
int DrawWithPreservedState(ID3D11Device* device, ID3D11DeviceContext* context, ID3D11RenderTargetView* target,
    ID3D11DepthStencilView* depth, const D3D11_RECT& scaledClip, const dx11z::WorldCamera* camera,
    UINT logicalW, UINT logicalH, UINT width, UINT height, UINT samples, bool mirror, const UINT* selected, UINT count, UINT cull,
    SubmitFailure* failure = nullptr);
}
