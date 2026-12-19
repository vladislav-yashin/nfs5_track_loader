#include "package-scene.h"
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
    std::array<unsigned, 6> words;
    bool operator==(const VertexKey&) const = default;
};
struct VertexHash {
    std::size_t operator()(const VertexKey& key) const {
        std::size_t hash = 2166136261u;
        for (const auto word : key.words) hash = (hash ^ word) * 16777619u;
        return hash;
    }
};
// RMth slots refer to the sorted, distinct keys of ALL operations, not just
// the active ones. Only support the single-texture static paths we can draw.
constexpr unsigned df=0x64660001, uv=0x75760001, vt=0x76740001;
constexpr unsigned ambient=0x46410001, renderState=0x52730001;
constexpr std::array<std::string_view,2> names{
    std::string_view("Opaque\0",7),std::string_view("FullAmbient\0",12)};

struct Layout {
    std::array<unsigned,3> slots{};
    bool cutout{};
    bool resolved{};
};

bool ResolveMaterial(Bytes material, const std::array<Bytes,2>& methods, Layout& layout) {
    if (material.size()<76 || Load<unsigned>(material,4)!=4 ||
        Load<std::uint16_t>(material,8)!=1) return false;
    const bool cutout=Tag(material,16,names[1]);
    if (!cutout && !Tag(material,16,names[0])) return false;
    const auto method=methods[cutout];
    if (method.size()<44 || Load<unsigned>(method,16)!=1) return false;
    const auto ops=Load<unsigned>(method,20), blocks=Load<unsigned>(method,24);
    if (!ops || ops>64 || !blocks || blocks>16 || 44+16*(ops+blocks)>method.size() ||
        Load<unsigned>(method,28)!=0 || Load<unsigned>(method,32)!=ops ||
        Load<unsigned>(method,36)!=0 || Load<unsigned>(method,40)!=1) return false;

    const auto mask=Load<unsigned>(material,12);
    struct Operation { unsigned key, type, param; };
    const Operation chain[]{
        {vt,0x8008,7},{0x49760001,0x8009,0}, // positions and their indices
        {uv,3,0},{0x49750001,0x800d,0},      // UVs and their indices
        cutout ? Operation{ambient,0x8005,0} : Operation{df,6,2},
        {renderState,8,0},{0x54780001,4,0},{1,0,0}
    };
    unsigned active=0;
    std::vector<unsigned> keys;
    keys.reserve(ops);
    for (unsigned j=0;j<ops;++j) {
        const auto at=44+16*j;
        const auto key=Load<unsigned>(method,at), flags=Load<unsigned>(method,at+12);
        keys.push_back(key);
        if (flags && !(flags&mask)) continue;
        if (active==std::size(chain) || key!=chain[active].key ||
            Load<unsigned>(method,at+4)!=chain[active].type ||
            Load<unsigned>(method,at+8)!=chain[active].param) return false;
        ++active;
    }
    if (active!=std::size(chain)) return false;
    std::sort(keys.begin(),keys.end());
    keys.erase(std::unique(keys.begin(),keys.end()),keys.end());
    const auto slot=[&](unsigned key) {
        return static_cast<unsigned>(std::lower_bound(keys.begin(),keys.end(),key)-keys.begin());
    };

    // Rs encodes blending and depth state. Do not silently flatten other
    // passes, state overrides, or per-material variations of FullAmbient.
    const auto payload=method.subspan(44+16*(ops+blocks));
    bool stateFound=false;
    for (unsigned j=0;j<blocks;++j) {
        const auto at=44+16*(ops+j);
        const auto key=Load<unsigned>(method,at), start=Load<unsigned>(method,at+4);
        const auto size=Load<unsigned>(method,at+8);
        if (start>payload.size() || size>payload.size()-start) return false;
        if (key==0x416d0001 && !cutout) continue; // inactive Am
        const unsigned expected[]{1,cutout ? 2u : 0u,0,1,0,0xffffffff};
        if (key!=renderState || stateFound || size!=sizeof expected ||
            std::memcmp(payload.data()+start,expected,size)) return false;
        stateFound=true;
    }
    if (!stateFound) return false;
    const auto overrides=Load<std::uint16_t>(material,10);
    if (cutout) {
        if (overrides!=1 || material.size()!=96 || Load<unsigned>(material,76)!=slot(ambient) ||
            Load<unsigned>(material,80)!=0 || Load<unsigned>(material,84)!=4 ||
            Load<unsigned>(material,92)!=0xff0000ff) return false;
    } else if (overrides || material.size()!=76) return false;

    layout={{slot(df),slot(uv),slot(vt)},cutout,true};
    return true;
}

struct Primitive {
    Bytes positions, uvs, indices, diffuse;
    unsigned article, draw, descriptor, corners;
};
}

static bool MatchesDigestMarker(std::span<const unsigned char> marker, const std::array<unsigned char,32>& digest, std::string_view prefix) {
    constexpr char hex[]="0123456789abcdef";
    if (marker.size()!=prefix.size()+64+1 || !Tag(marker,0,prefix) || marker.back()!='\n') return false;
    auto at=prefix.size();
    for (const auto byte : digest) {
        if (marker[at++]!=hex[byte>>4] || marker[at++]!=hex[byte&15]) return false;
    }
    return true;
}

bool MatchesSamplerMarker(std::span<const unsigned char> marker, const std::array<unsigned char,32>& digest) {
    return MatchesDigestMarker(marker,digest,"NFS5-CRP-SAMPLERS-1 ");
}

bool MatchesDiffuseMarker(std::span<const unsigned char> marker, const std::array<unsigned char,32>& digest) {
    return MatchesDigestMarker(marker,digest,"NFS5-CRP-DIFFUSE-1 ");
}

bool ReadPackageGeometry(std::span<const unsigned char> file, std::vector<AtlasMaterial>& result,
                         bool materialAddressing, bool bakedDiffuse) {
    if (file.size()<64 || file.size()>MaxPackageGeometryBytes || !Tag(file,0,"karT")) return false;
    const unsigned articles = Load<unsigned>(file, 4) >> 5;
    const unsigned ancillary = Load<unsigned>(file, 8);
    if (!articles || articles > 65536 || !ancillary || ancillary > 8192 ||
        16 + 16 * (articles + ancillary) > file.size()) return false;
    std::vector<Bytes> materials;
    std::array<Bytes,2> methods{};
    for (unsigned i = articles; i < articles + ancillary; ++i) {
        const auto at = 16 + i * 16;
        if (LowerTag(file, at + 2, "tm"))
            materials.push_back(ReadPart(file, at).data(file));
        if (LowerTag(file,at,"htmr")) {
            const auto method=ReadPart(file,at).data(file);
            if (method.size()<16) return false;
            for (unsigned j=0;j<names.size();++j) {
                if (!Tag(method,0,names[j])) continue;
                if (!methods[j].empty()) return false;
                methods[j]=method;
            }
        }
    }
    constexpr std::string_view streams[]{std::string_view("\0\0fd",4),
        std::string_view("\0\0vu",4),std::string_view("\0\0tv",4)};
    constexpr std::array<unsigned,3> strides{4,8,16}, kinds{3,2,0}, declarations{0xffff0000,0x00010000,0};
    constexpr unsigned char triangleList[]{3,0,2,2};
    constexpr unsigned char primitiveSuffix[]{1,0,'v','I',0,0,0,0,1,0,'u','I'};
    std::vector<Layout> layouts(materials.size());
    std::vector<std::vector<Primitive>> groups(materials.size());
    unsigned totalCorners=0, totalRanges=0, totalVertices=0;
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
        if (duplicateStream || pools[1].empty() || pools[2].empty()) return false;

        unsigned draw=0;
        for (unsigned j = 0; j < article.count; ++j) {
            const auto part = ReadPart(file, static_cast<unsigned>(start) + 16*j);
            if (!LowerTag(file, part.at+2, "rp")) continue;
            const auto data=part.data(file);
            const unsigned corners=part.count;
            if (!corners || corners > 65535 || corners % 3 || (part.meta & 255) != 3 ||
                data.size()<48 || std::memcmp(data.data(), triangleList, 4) ||
                Load<unsigned>(data,44)!=2) return false;
            const auto id=Load<std::uint16_t>(data,4);
            if (id>=materials.size()) return false;
            auto& layout=layouts[id];
            if (!layout.resolved && !ResolveMaterial(materials[id],methods,layout)) return false;
            const unsigned count=layout.cutout ? 2 : 3;
            const unsigned suffix=48+16*count, indexBase=suffix+16;
            if (Load<unsigned>(data,40)!=count || data.size()!=indexBase+2*corners ||
                std::memcmp(data.data()+suffix,primitiveSuffix,12) ||
                Load<unsigned>(data,suffix+12)!=corners) return false;
            std::array<Bytes,3> slices{};
            for (unsigned stream=0;stream<count;++stream) {
                const auto at=48+16*stream;
                const auto kind=Load<std::uint16_t>(data,at+10);
                const auto k=std::find(kinds.begin(),kinds.end(),kind)-kinds.begin();
                const auto first=Load<unsigned>(data,at+4), size=unsigned(Load<std::uint16_t>(data,at+8));
                if (k==3 || (!k && layout.cutout) || !slices[k].empty() ||
                    Load<unsigned>(data,at)!=layout.slots[k] || Load<unsigned>(data,at+12)!=declarations[k] ||
                    !size || size%strides[k] || first%strides[k] ||
                    first>pools[k].size() || size>pools[k].size()-first) return false;
                slices[k]=pools[k].subspan(first,size);
            }
            if (!layout.cutout) {
                if (slices[0].size()!=4*corners) return false;
                for (unsigned k=0;k<corners;++k) {
                    const unsigned argb=Load<unsigned>(slices[0],4*k);
                    if (bakedDiffuse ? (argb >> 24)!=255 : argb!=0xffffffffu) return false;
                }
            }
            if (++totalRanges>120000 || (totalCorners+=corners)>12000000) return false;
            groups[id].push_back({slices[2],slices[1],data.subspan(indexBase),slices[0],i,draw++,part.at,corners});
        }
    }
    if (!totalRanges) return false;

    // Retain a deduplication table for only one u16 chunk at a time on x86.
    // Material order and source draw order inside each material stay stable.
    std::vector<AtlasMaterial> ready;
    for (unsigned id=0;id<groups.size();++id) {
        std::unordered_map<VertexKey,unsigned,VertexHash> lookup;
        for (const auto& primitive : groups[id]) {
            const auto corners=primitive.corners;
            if (ready.empty() || ready.back().material!=id || ready.back().vertices.size()+corners>65536 ||
                ready.back().indices.size()+corners>4000000) {
                if (ready.size()>=4096) return false;
                lookup.clear();
                auto& mesh=ready.emplace_back();
                mesh.material=id;
                mesh.cutout=layouts[id].cutout;
                // ResolveMaterial verified the single texture and >=76 bytes.
                // Legacy templates may contain zeros here without any intent
                // to clamp; an unknown word invalidates only this pair.
                if (materialAddressing) {
                    const auto u=Load<unsigned>(materials[id],68), v=Load<unsigned>(materials[id],72);
                    if (u<=1 && v<=1) {
                        mesh.clampU=u==0;
                        mesh.clampV=v==0;
                    }
                }
                std::memcpy(mesh.texture,materials[id].data()+40,4);
            }
            auto& mesh=ready.back();
            AtlasRange range{primitive.article,primitive.draw,primitive.descriptor,
                             static_cast<unsigned>(mesh.indices.size()),corners,
                             {INFINITY,INFINITY,INFINITY},{-INFINITY,-INFINITY,-INFINITY}};
            for (unsigned k=0;k<corners;++k) {
                const auto xyz=16u*primitive.indices[k], uvOffset=8u*primitive.indices[corners+k];
                if (xyz+16>primitive.positions.size() || uvOffset+8>primitive.uvs.size()) return false;
                dx11z::WorldAtlasVertex vertex{};
                std::memcpy(vertex.m_Position,primitive.positions.data()+xyz,12);
                std::memcpy(vertex.m_Uv,primitive.uvs.data()+uvOffset,8);
                for (unsigned d=0;d<3;++d) {
                    if (!std::isfinite(vertex.m_Position[d])) return false;
                    range.lower[d]=std::min(range.lower[d],vertex.m_Position[d]);
                    range.upper[d]=std::max(range.upper[d],vertex.m_Position[d]);
                }
                if (!std::isfinite(vertex.m_Uv[0]) || !std::isfinite(vertex.m_Uv[1])) return false;
                VertexKey key{};
                std::memcpy(key.words.data(),&vertex,sizeof vertex);
                const unsigned argb=primitive.diffuse.empty() ? 0xffffffffu : Load<unsigned>(primitive.diffuse,4*k);
                const unsigned rgba=(argb & 0xff00ff00u) | ((argb & 255u)<<16) | ((argb>>16)&255u);
                key.words[5]=rgba;
                const auto [entry,inserted]=lookup.try_emplace(key,mesh.vertices.size());
                if (inserted) {
                    if (entry->second>65535 || ++totalVertices>2000000) return false;
                    mesh.vertices.push_back(vertex);
                    if (bakedDiffuse) mesh.diffuse.push_back(rgba);
                }
                mesh.indices.push_back(static_cast<std::uint16_t>(entry->second));
            }
            mesh.ranges.push_back(range);
        }
    }
    result=std::move(ready);
    return true;
}
}
