#pragma once

#include "world-atlas.h"

struct MirrorClip {
    double planes[5][4]{};
    float nearZ{};
    bool ready{};

    static bool ProjectsUpright(const dx11z::WorldCamera& camera) {
        // The game's world vertical is +Y and pixel Y increases downwards.
        // At the projection center, world up must move towards smaller pixel Y.
        const double vertical = double(camera.m_Eye[1][1]) * camera.m_Mapping[1];
        return std::isfinite(vertical) && vertical < 0.0;
    }

    bool Set(const dx11z::WorldCamera& camera, const D3D11_RECT& clip, float nearPlane) {
        ready = false;
        const double ox = camera.m_ScreenOffset[0], oy = camera.m_ScreenOffset[1];
        // A partially clipped view can still have the main camera active during a transition.
        if (!(nearPlane > 0 && nearPlane < 5 && ox >= clip.left && ox <= clip.right
              && oy >= clip.top && oy <= clip.bottom && std::abs(camera.m_Mapping[0]) > 1
              && std::abs(camera.m_Mapping[1]) > 1 && ProjectsUpright(camera))) return false;
        const double pad = std::max(10.0, 0.075 * (clip.right - clip.left));
        for (unsigned j = 0; j < 4; ++j) {
            const double z = camera.m_Eye[2][j];
            const double x = double(camera.m_Eye[0][j]) * camera.m_Mapping[0];
            const double y = double(camera.m_Eye[1][j]) * camera.m_Mapping[1];
            if (!std::isfinite(z) || !std::isfinite(x) || !std::isfinite(y)) return false;
            planes[0][j] = z;
            planes[1][j] = x + (ox - clip.left + pad) * z;
            planes[2][j] = -x + (clip.right + pad - ox) * z;
            planes[3][j] = y + (oy - clip.top + pad) * z;
            planes[4][j] = -y + (clip.bottom + pad - oy) * z;
        }
        nearZ = nearPlane;
        ready = true;
        return true;
    }

    bool Reject(const AtlasRange& box) const {
        if (!ready) return false;
        auto support = [&](const double* plane, bool maximum) {
            double result = plane[3];
            for (unsigned j = 0; j < 3; ++j)
                result += plane[j] * ((plane[j] >= 0) == maximum ? box.upper[j] : box.lower[j]);
            return result;
        };
        if (support(planes[0], true) < nearZ - 0.35) return true;
        // Leave geometry touching the near plane to the native clipper.
        if (!(support(planes[0], false) > nearZ + 0.35)) return false;
        for (unsigned i = 1; i < 5; ++i)
            if (support(planes[i], true) < -1.0) return true;
        return false;
    }
};
