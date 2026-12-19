// Standalone x86 regression. No game binaries, textures or local packages.
#include "package-scene.h"
#include <cassert>
#include <cstdio>

namespace {
using Bytes=std::vector<unsigned char>;
void Put(Bytes& data,unsigned offset,unsigned value) {
    std::memcpy(data.data()+offset,&value,4);
}
void Words(Bytes& data,unsigned offset,std::initializer_list<unsigned> words) {
    for (auto value : words) {
        Put(data,offset,value);
        offset+=4;
    }
}

Bytes Method(bool mask) {
    // Deliberately omit unused operations from the shipped tables. The
    // inactive normal still occupies a slot; the second VT must not.
    Bytes data(44+10*16+16+24);
    std::strcpy(reinterpret_cast<char*>(data.data()),mask?"FullAmbient":"Opaque");
    data[13]='x'; // bytes after the NUL are padding, not part of the name
    Words(data,16,{1,10,1,0,10,0,1});
    Words(data,44,{
        0x246e0001,0x8008,0x8000,0x20, 0x76740001,0x800e,7,1,
        0x76740001,0x8008,7,0x10000, 0x49760001,0x8009,0,0x10000,
        0x75760001,3,0,0x20002, 0x49750001,0x800d,0,0x20000,
        mask?0x46410001u:0x64660001u,mask?0x8005u:6u,mask?0u:2u,mask?0u:0x40008u,
        0x52730001,8,0,0, 0x54780001,4,0,0, 1,0,0,0});
    Words(data,204,{0x52730001,0,24,0,1,mask?2u:0u,0,1,0,0xffffffff});
    return data;
}

Bytes Material(bool mask) {
    Bytes data(mask?96:76);
    Words(data,4,{4,mask?0x10001u:1u,0x30008});
    std::strcpy(reinterpret_cast<char*>(data.data()+16),mask?"FullAmbient":"Opaque");
    std::memcpy(data.data()+40,"same",4); // both paths can share a texture
    if (mask) Words(data,76,{2,0,4,0,0xff0000ff});
    return data;
}

Bytes Triangle(bool mask) {
    const unsigned base=mask?96:112;
    Bytes data(base+6);
    Words(data,0,{0x02020003,mask?0x80000001u:0x80000000u});
    Words(data,40,{mask?2u:3u,2});
    if (!mask) Words(data,48,{6,0,0x3000c,0xffff0000});
    // Different slots from a day-track template, and VT before UV.
    Words(data,base-48,{8,0,48,0, 7,0,0x20018,0x10000});
    Words(data,base-16,{0x49760001,0,0x49750001,3});
    const unsigned char indices[]{0,1,2,2,1,0};
    std::memcpy(data.data()+base,indices,6);
    return data;
}

struct Fixture {
    Bytes bytes=Bytes(192);
    unsigned maskMethod, opaqueMaterial, maskMaterial, maskTriangle, opaqueTriangle, colors, uv;
    unsigned Part(unsigned at,const char* tag,Bytes data,unsigned count=1) {
        const auto start=static_cast<unsigned>((bytes.size()+15)&~15u);
        bytes.resize(start);
        std::memcpy(bytes.data()+at,tag,4);
        Words(bytes,at+4,{(unsigned(data.size())<<8)|3,count,start-at});
        bytes.insert(bytes.end(),data.begin(),data.end());
        return start;
    }
    Fixture() {
        std::memcpy(bytes.data(),"karT",4);
        Words(bytes,4,{32,4});
        std::memcpy(bytes.data()+16,"itrA",4);
        Words(bytes,24,{6,5});
        Part(32,"htMR",Method(false));
        maskMethod=Part(48,"htMR",Method(true));
        opaqueMaterial=Part(64,"\0\0tm",Material(false));
        maskMaterial=Part(80,"\1\0tm",Material(true));
        static constexpr char name[]="Circuit model mixed";
        Part(96,"emaN",Bytes(name,name+sizeof name));
        colors=Part(112,"\0\0fd",Bytes(12,255),3);
        Bytes texcoords(24),positions(48);
        Put(texcoords,16,0x3f800000);
        Put(positions,16,0x3f800000);
        Put(positions,36,0x3f800000);
        uv=Part(128,"\0\0vu",texcoords,3);
        Part(144,"\0\0tv",positions,3);
        maskTriangle=Part(160,"\0\0rp",Triangle(true),3);
        opaqueTriangle=Part(176,"\1\0rp",Triangle(false),3);
    }
};
}

int main() {
    const Fixture f;
    std::vector<AtlasMaterial> atlas;
    assert(external::ReadPackageGeometry(f.bytes,atlas));
    assert(atlas.size()==2 && !atlas[0].cutout && atlas[1].cutout);
    assert(atlas[0].ranges[0].draw==1 && atlas[1].ranges[0].draw==0);
    assert(!std::memcmp(atlas[0].texture,atlas[1].texture,4));
    assert(atlas[1].indices.size()==3 && atlas[1].vertices.size()==3);
    assert(atlas[1].vertices[0].m_Uv[0]==1 && atlas[1].vertices[1].m_Position[0]==1);
    std::vector<AtlasAddress> addresses;
    assert(BuildAtlasDirectory(atlas,addresses,f.bytes.size()));
    assert(addresses.size()==2 && addresses.front().descriptor==160 && addresses.front().material==1);

    // A material template may be zero-filled or contain mixed words. Neither
    // opts a legacy package in. A valid marker is tied to one final CRP only.
    assert(!atlas[0].clampU && !atlas[0].clampV && !atlas[1].clampU && !atlas[1].clampV);
    constexpr std::string_view text="NFS5-CRP-SAMPLERS-1 "
        "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f\n";
    static_assert(text.size()==external::SamplerMarkerBytes);
    std::array<unsigned char,32> digest{};
    for (unsigned i=0;i<digest.size();++i) digest[i]=static_cast<unsigned char>(i);
    Bytes marker(text.begin(),text.end());
    assert(external::MatchesSamplerMarker(marker,digest));
    assert(!external::MatchesSamplerMarker({},digest));
    auto stale=digest;
    stale.back()^=1;
    assert(!external::MatchesSamplerMarker(marker,stale));
    for (const auto i : {0u,18u,20u,83u,84u}) {
        auto wrong=marker;
        wrong[i]^=1; // magic, version 0, first and last hash nibbles, terminator
        assert(!external::MatchesSamplerMarker(wrong,digest));
    }
    marker.push_back(0);
    assert(!external::MatchesSamplerMarker(marker,digest));
    marker.resize(marker.size()-2);
    assert(!external::MatchesSamplerMarker(marker,digest));

    auto pairs=f.bytes;
    Words(pairs,f.opaqueMaterial+68,{0,1});
    Words(pairs,f.maskMaterial+68,{1,0});
    assert(external::ReadPackageGeometry(pairs,atlas));
    for (const auto& m : atlas) assert(!m.clampU && !m.clampV);
    assert(external::ReadPackageGeometry(pairs,atlas,true));
    assert(atlas[0].clampU && !atlas[0].clampV && !atlas[1].clampU && atlas[1].clampV);
    Words(pairs,f.opaqueMaterial+68,{1,1});
    Words(pairs,f.maskMaterial+68,{0,0});
    assert(external::ReadPackageGeometry(pairs,atlas,true));
    assert(!atlas[0].clampU && !atlas[0].clampV && atlas[1].clampU && atlas[1].clampV);
    Words(pairs,f.opaqueMaterial+68,{2,0});
    assert(external::ReadPackageGeometry(pairs,atlas,true));
    assert(!atlas[0].clampU && !atlas[0].clampV && atlas[1].clampU && atlas[1].clampV);
    Words(pairs,f.maskMaterial+68,{0,0xffffffff});
    assert(external::ReadPackageGeometry(pairs,atlas,true));
    for (const auto& m : atlas) assert(!m.clampU && !m.clampV);

    // Reject malformed or unknown data without ever publishing a partial mesh.
    auto reject=[&](unsigned at,unsigned value) {
        auto malformed=f.bytes;
        Put(malformed,at,value);
        assert(!external::ReadPackageGeometry(malformed,atlas));
        assert(atlas.size()==2 && atlas[1].ranges.front().descriptor==160);
    };
    reject(f.maskMethod+20,0xffffffff); // RMth operation table overrun
    reject(f.maskMethod+44+2*16+4,0x800e); // unsupported active position layer
    reject(f.maskMethod+224,0); // FullAmbient without source-alpha blend
    reject(f.maskMaterial+16,0); // unknown method
    reject(f.maskMaterial+76,5); // not the FA block
    reject(f.maskTriangle+40,3); // Opaque stream count on FullAmbient
    reject(f.maskTriangle+48,11); // inherited Opaque VT slot
    reject(f.maskTriangle+72,24); // second VT instead of UV
    reject(f.maskTriangle+68,8); // window past UV pool
    reject(f.maskTriangle+96,0x00020103); // position index out of bounds
    reject(f.opaqueTriangle+48,9); // Opaque must also resolve RMth slots
    reject(f.uv,0x7fc00000); // NaN
    reject(f.colors,0xff000000); // non-white diffuse is not a white default

    auto shaded=f.bytes;
    Put(shaded,f.colors,0xff122334);
    assert(external::ReadPackageGeometry(shaded,atlas,false,true));
    assert(atlas[0].diffuse.size()==atlas[0].vertices.size());
    assert(atlas[0].diffuse.front()==0xff342312);
    Put(shaded,f.colors,0x80122334);
    assert(!external::ReadPackageGeometry(shaded,atlas,false,true));

    auto maskOnly=f.bytes;
    Put(maskOnly,24,5); // no Opaque primitive
    Put(maskOnly,112,0); // and no DF pool
    assert(external::ReadPackageGeometry(maskOnly,atlas));
    assert(atlas.size()==1 && atlas[0].cutout);
    std::puts("Mixed CRP regressions passed.");
}
