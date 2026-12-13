#pragma once
#include <windows.h>
#include <d3d11.h>
#include <array>
#include <cstdint>
#include <memory>
#include <vector>
#include <unordered_map>

namespace dx11z {
    struct WorldCamera
    {
        float m_Eye[3][4];
        float m_Mapping[4];
        float m_ScreenOffset[4];
    };

    struct WorldAtlasVertex { float m_Position[3], m_Uv[2]; };
    static_assert(sizeof(WorldAtlasVertex)==20);
}
