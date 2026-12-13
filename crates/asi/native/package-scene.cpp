#include "package-scene.h"
#include <map>
#include <unordered_map>

namespace external {
namespace {
using Bytes = std::span<const unsigned char>;
template<class T> T Load(Bytes bytes, std::size_t offset) {
    T value;
    std::memcpy(&value, bytes.data() + offset, sizeof value);
    return value;
}

bool Tag(Bytes bytes, std::size_t offset, std::string_view expected) {
    return std::memcmp(bytes.data() + offset, expected.data(), expected.size()) == 0;
}
bool LowerTag(Bytes bytes, std::size_t offset, std::string_view expected) {
    for(unsigned i=0;i<expected.size();++i) {
        const auto c=bytes[offset+i];
        if ((c>='A' && c<='Z' ? c+('a'-'A') : c)!=expected[i]) return false;
    }
    return true;
}

struct Part {
    unsigned at, meta, count, offset;
    Bytes data(Bytes file) const {
        const auto start = std::uint64_t(at) + offset;
        const auto size = meta >> 8;
        if (!offset || start % 16 || start > file.size() || size > file.size() - start) return {};
        return file.subspan(static_cast<std::size_t>(start), size);
    }
};

Part ReadPart(Bytes bytes, unsigned at) {
    return {at, Load<unsigned>(bytes, at + 4), Load<unsigned>(bytes, at + 8),
            Load<unsigned>(bytes, at + 12)};
}

struct VertexKey {
    std::array<unsigned, 5> words;
    bool operator==(const VertexKey&) const = default;
};
struct VertexHash {
    std::size_t operator()(const VertexKey& key) const {
        std::size_t hash = 2166136261u;
        for (const auto word : key.words) hash = (hash ^ word) * 16777619u;
        return hash;
    }
};
struct Group {
    AtlasMaterial mesh;
    std::unordered_map<VertexKey, unsigned, VertexHash> lookup;
};
}

bool ReadPackageGeometry(std::span<const unsigned char> file, std::vector<AtlasMaterial>& result) {
    if (file.size() < 64 || file.size() > 128u*1024*1024 || !Tag(file, 0, "karT")) return false;
    const unsigned articles = Load<unsigned>(file, 4) >> 5;
    const unsigned ancillary = Load<unsigned>(file, 8);
    if (!articles || articles > 65536 || !ancillary || ancillary > 8192 ||
        16 + 16 * (articles + ancillary) > file.size()) return false;
    std::vector<Bytes> materials;
    for (unsigned i = articles; i < articles + ancillary; ++i) {
        const auto at = 16 + i * 16;
        if (LowerTag(file, at + 2, "tm"))
            materials.push_back(ReadPart(file, at).data(file));
    }
    constexpr std::string_view streams[]{std::string_view("\0\0fd",4),
        std::string_view("\0\0vu",4),std::string_view("\0\0tv",4)};
    constexpr std::array<unsigned,3> strides{4,8,16}, kinds{3,2,0}, declarations{0xffff0000,0x00010000,0};
    constexpr unsigned char triangleList[]{3,0,2,2};
    constexpr unsigned char primitiveSuffix[]{1,0,'v','I',0,0,0,0,1,0,'u','I'};
    std::map<unsigned,std::vector<Group>> groups;
    unsigned totalCorners=0, totalRanges=0, totalVertices=0;
    unsigned totalGroups=0;
    for (unsigned i = 0; i < articles; ++i) {
        const auto at = 16 + 16*i;
        const auto article = ReadPart(file, at);
        const auto start = std::uint64_t(at) + 16ull*article.offset;
        if (!Tag(file, at, "itrA") || !article.offset || article.count > 4096 ||
            start + 16*article.count > file.size()) return false;
        bool circuitModel=false;
        std::array<Bytes,3> pools{};
        std::array<bool,3> found{};
        bool duplicateStream=false;
        for (unsigned j = 0; j < article.count; ++j) {
            const auto part = ReadPart(file, static_cast<unsigned>(start) + 16*j);
            if (LowerTag(file, part.at, "eman")) {
                const auto data=part.data(file);
                circuitModel |= data.size() >= 14 && Tag(data, 0, "Circuit model ");
            }
            for (unsigned k=0;k<3;++k) {
                if (!LowerTag(file, part.at, streams[k])) continue;
                duplicateStream |= found[k];
                found[k]=true;
                pools[k]=part.data(file);
            }
        }
        if (!circuitModel) continue;
        if (duplicateStream || std::any_of(pools.begin(), pools.end(), [](auto pool){ return pool.empty(); })) return false;

        unsigned draw=0;
        for (unsigned j = 0; j < article.count; ++j) {
            const auto part = ReadPart(file, static_cast<unsigned>(start) + 16*j);
            if (!LowerTag(file, part.at+2, "rp")) continue;
            const auto data=part.data(file);
            const unsigned corners=part.count;
            if (!corners || corners > 65535 || corners % 3 || (part.meta & 255) != 3 ||
                data.size() != 112 + 2*corners || std::memcmp(data.data(), triangleList, 4) ||
                std::memcmp(data.data()+96, primitiveSuffix, 12) || Load<unsigned>(data, 40)!=3 ||
                Load<unsigned>(data, 44)!=2 || Load<unsigned>(data, 108)!=corners) return false;
            const auto id=Load<std::uint16_t>(data, 4);
            if (id >= materials.size() || materials[id].size() < 44 ||
                !Tag(materials[id], 16, std::string_view("Opaque\0",7))) return false;
            std::array<Bytes,3> slices{};
            for (unsigned k=0;k<3;++k) {
                const auto at=48+16*k;
                const auto first=Load<unsigned>(data,at+4), size=unsigned(Load<std::uint16_t>(data,at+8));
                if (Load<unsigned>(data,at)!=9+k || Load<unsigned>(data,at+12)!=declarations[k] ||
                    Load<std::uint16_t>(data,at+10)!=kinds[k] || !size || size%strides[k] ||
                    first>pools[k].size() || size>pools[k].size()-first) return false;
                slices[k]=pools[k].subspan(first,size);
            }
            if (slices[0].size()!=4*corners ||
                !std::all_of(slices[0].begin(),slices[0].end(),[](auto color){return color==255;})) return false;
            auto& chunks=groups[id];
            if (chunks.empty() || chunks.back().mesh.vertices.size()+corners>65536 ||
                chunks.back().mesh.indices.size()+corners>4000000) {
                if (++totalGroups>4096) return false;
                chunks.emplace_back();
            }
            auto& group=chunks.back();
            group.mesh.material=id;
            std::memcpy(group.mesh.texture, materials[id].data()+40, 4);
            if (++totalRanges>120000 || (totalCorners+=corners)>12000000) return false;
            AtlasRange range{i,draw++,part.at,static_cast<unsigned>(group.mesh.indices.size()),corners,
                             {INFINITY,INFINITY,INFINITY},{-INFINITY,-INFINITY,-INFINITY}};
            for (unsigned k=0;k<corners;++k) {
                const auto xyz=16u*data[112+k], uv=8u*data[112+corners+k];
                if (xyz+16>slices[2].size() || uv+8>slices[1].size()) return false;
                dx11z::WorldAtlasVertex vertex{};
                std::memcpy(vertex.m_Position,slices[2].data()+xyz,12);
                std::memcpy(vertex.m_Uv,slices[1].data()+uv,8);
                for (unsigned d=0;d<3;++d) {
                    if (!std::isfinite(vertex.m_Position[d])) return false;
                    range.lower[d]=std::min(range.lower[d],vertex.m_Position[d]);
                    range.upper[d]=std::max(range.upper[d],vertex.m_Position[d]);
                }
                if (!std::isfinite(vertex.m_Uv[0]) || !std::isfinite(vertex.m_Uv[1])) return false;
                VertexKey key{};
                std::memcpy(key.words.data(),&vertex,sizeof vertex);
                const auto [entry,inserted]=group.lookup.try_emplace(key,group.mesh.vertices.size());
                if (inserted) {
                    if (entry->second>65535 || ++totalVertices>2000000) return false;
                    group.mesh.vertices.push_back(vertex);
                }
                group.mesh.indices.push_back(static_cast<std::uint16_t>(entry->second));
            }
            group.mesh.ranges.push_back(range);
        }
    }
    if (groups.empty()) return false;
    std::vector<AtlasMaterial> ready;
    ready.reserve(totalGroups);
    for (auto& entry : groups)
        for (auto& group : entry.second) ready.push_back(std::move(group.mesh));
    result=std::move(ready);
    return true;
}
}
