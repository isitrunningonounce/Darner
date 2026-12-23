// The layer's use of D3D12 Memory Allocator (D3D12MemAlloc.h, D3D12MemAlloc.cpp: AMD's, v3.3.0, as
// released; LICENSE.txt, NOTICES.txt), as C functions for `darner_gpu::texheap`.
//
// A texture is placed in a piece of a heap of one of three pools of the allocator's: by what the heap
// may hold (textures that are targets, and those that are not: as the lowest heap tier wants them),
// and the textures placed on 4 KiB apart from the others (below).
// The pools have a fixed heap size. That is what keeps the allocator's own budget rule out: in its
// default pools, and in a pool that sizes its heaps itself, an allocation made while the process is
// over the system's budget gets a heap of its own before the heaps there are looked at
// (`CalcAllocationParams`, `AllocateMemory`), so their free space is never taken again and every
// texture is a heap. A pool with a fixed heap size has no such path. Whether a pool may make a heap
// is the caller's word (`grow`).
//
// A small texture is placed on 4 KiB where the host allows it (`on_4k`): at the default alignment
// every texture takes a multiple of 64 KiB, and most streamed textures are smaller than that. The
// allocator asks for it only on its own `CreateResource` path, which would own the texture; here
// the caller's `AllocateMemory` is given the sizes the device answers. These textures have heaps of
// their own: tens of thousands of pieces of a few KiB, taken and given back among pieces of
// megabytes, leave free space in which no large texture fits, and a heap is then made for one with
// hundreds of megabytes free (a drive as a Series S: 12 heaps made so with 600 to 870 MB free).
//
// The piece is the texture's private data, so it goes back to the allocator when the host destroys
// the texture, whoever held it last.
//
// Reverse ReBAR (`DARNER_RRB`, off by default): a fourth pool whose heaps are in the PC's memory, not
// the card's, for textures that are no targets and that no shader writes. A texture that finds no room in the card's heaps
// while no new card heap may be made (the use at Reverse ReBAR's line, `crate::cardmem` `rrb_room`)
// goes there, so the card's use stays under that line; once the pool is full, textures take the
// card's heaps as without it.
// Its heap properties are the first of a few that the device takes for a heap and a texture.
//
// A heap goes back to the system only when it is empty, and a few long-lived textures keep one of
// 64 MB. So each piece is counted with its heap (`Piece`, `Heaps::taken`), the heaps that hold least
// can be named (`darner_d3d12ma_sparse`), and a texture of one can be placed again in the free space
// of a heap that holds more (`darner_d3d12ma_relocate`), for `crate::mips` `compact` to copy it there.
// (LarpCity pull request 5691, as Vodka has it.)
#include "D3D12MemAlloc.h"

#include <algorithm>
#include <atomic>
#include <mutex>
#include <new>
#include <unordered_map>
#include <vector>

// {5C2E8E1B-93F4-4B0C-A6D1-3E7F0B2A9C44}
static const GUID PIECE = { 0x5c2e8e1b, 0x93f4, 0x4b0c, { 0xa6, 0xd1, 0x3e, 0x7f, 0x0b, 0x2a, 0x9c, 0x44 } };

struct Heaps {
    D3D12MA::Allocator* allocator;
    // [0] textures that are no targets, [1] targets, [2] textures placed on 4 KiB (no targets),
    // [3] RRB's textures in the PC's memory (no targets, none that shaders write; null when RRB is off or refused).
    D3D12MA::Pool* pools[4];
    UINT64 block;
    // The bytes of the pieces taken in each heap of the pools, and the heap's pool.
    struct Held {
        UINT64 taken;
        int pool;
    };
    std::mutex lock;
    std::unordered_map<ID3D12Heap*, Held> taken;
};

// The pools whose textures may move: on the card, no targets.
static bool moves(int pool) { return pool == 0 || pool == 2; }

// A texture's piece, as its private data: the allocator's allocation and, for a piece of a pool's
// heap, its count in `Heaps::taken`, both given back with the last reference.
struct Piece final : IUnknown {
    std::atomic<ULONG> refs{1};
    Heaps* heaps;
    D3D12MA::Allocation* allocation;
    ID3D12Heap* heap;
    UINT64 size;
    // The pool it is of; -1: a heap of its own.
    int pool;

    // Counting it is the last step: where that throws, nothing is counted.
    Piece(Heaps* h, D3D12MA::Allocation* a, int p) : heaps(h), allocation(a), heap(a->GetHeap()), size(a->GetSize()), pool(p) {
        if (pool < 0) return;
        std::lock_guard<std::mutex> g(heaps->lock);
        Heaps::Held& held = heaps->taken[heap];
        held.taken += size;
        held.pool = pool;
    }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** out) override {
        if (!IsEqualIID(riid, __uuidof(IUnknown))) {
            *out = nullptr;
            return E_NOINTERFACE;
        }
        *out = static_cast<IUnknown*>(this);
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG left = --refs;
        if (left != 0) return left;
        if (pool >= 0) {
            std::lock_guard<std::mutex> g(heaps->lock);
            auto it = heaps->taken.find(heap);
            if (it != heaps->taken.end()) {
                it->second.taken -= (std::min)(it->second.taken, size);
                if (it->second.taken == 0) heaps->taken.erase(it);
            }
        }
        allocation->Release();
        delete this;
        return 0;
    }
};

// The piece holding `allocation`; none where there is no memory for it, and the allocation is then
// given back.
static Piece* piece_for(Heaps* heaps, D3D12MA::Allocation* allocation, int pool) noexcept {
    try {
        return new Piece(heaps, allocation, pool);
    } catch (...) {
        allocation->Release();
        return nullptr;
    }
}

// The piece `texture` holds, with a reference; none for a texture not placed here.
static Piece* piece_of(ID3D12Resource* texture) {
    IUnknown* held = nullptr;
    UINT size = sizeof(held);
    if (FAILED(texture->GetPrivateData(PIECE, &size, &held)) || size != sizeof(held) || !held) return nullptr;
    return static_cast<Piece*>(held);
}

// A texture of `desc` in `state` at `piece`, which it holds from then on; the piece is given back
// where the texture cannot be made.
static HRESULT made_at(ID3D12Device* device, Piece* piece, const D3D12_RESOURCE_DESC* desc, D3D12_RESOURCE_STATES state,
                       ID3D12Resource** texture) {
    HRESULT hr = device->CreatePlacedResource(piece->heap, piece->allocation->GetOffset(), desc, state, nullptr,
                                              IID_PPV_ARGS(texture));
    if (SUCCEEDED(hr)) hr = (*texture)->SetPrivateDataInterface(PIECE, piece);
    // The texture holds the piece now; where it does not, this gives the piece back.
    piece->Release();
    if (FAILED(hr) && *texture) {
        (*texture)->Release();
        *texture = nullptr;
    }
    return hr;
}

static D3D12_HEAP_FLAGS holds(int target) {
    return target ? D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES : D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES;
}

// Heap properties in the PC's memory that the device takes for a heap of textures that are no
// targets and a texture placed in it (a heap of 64 KiB and a small texture, made and let go).
static bool ram_takes(ID3D12Device* device, const D3D12_HEAP_PROPERTIES& props) {
    D3D12_HEAP_DESC hd = {};
    hd.SizeInBytes = 64 << 10;
    hd.Properties = props;
    hd.Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES;
    ID3D12Heap* heap = nullptr;
    if (FAILED(device->CreateHeap(&hd, IID_PPV_ARGS(&heap)))) return false;
    D3D12_RESOURCE_DESC rd = {};
    rd.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D;
    rd.Width = 64;
    rd.Height = 64;
    rd.DepthOrArraySize = 1;
    rd.MipLevels = 1;
    rd.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    rd.SampleDesc.Count = 1;
    ID3D12Resource* texture = nullptr;
    const HRESULT hr = device->CreatePlacedResource(heap, 0, &rd, D3D12_RESOURCE_STATE_COMMON, nullptr, IID_PPV_ARGS(&texture));
    if (texture) texture->Release();
    heap->Release();
    return SUCCEEDED(hr);
}

// The allocator and its pools of heaps of `block` bytes; with `ram_blocks` RRB's pool of at most that
// many heaps in the PC's memory (`ram_way`: 0 none, 1 no CPU access, 2 write-combined).
extern "C" HRESULT darner_d3d12ma_create(ID3D12Device* device, IDXGIAdapter* adapter, UINT64 block,
                                          UINT32 ram_blocks, UINT32* ram_way, Heaps** heaps) {
    *ram_way = 0;
    *heaps = nullptr;
    D3D12MA::ALLOCATOR_DESC desc = {};
    desc.pDevice = device;
    desc.pAdapter = adapter;
    // A heap is not zeroed at its making: a piece holds what the texture before it held anyway.
    desc.Flags = D3D12MA::ALLOCATOR_FLAG_DEFAULT_POOLS_NOT_ZEROED;
    Heaps* const all = new (std::nothrow) Heaps{};
    if (!all) return E_OUTOFMEMORY;
    Heaps& made = *all;
    made.block = block;
    HRESULT hr = D3D12MA::CreateAllocator(&desc, &made.allocator);
    for (int i = 0; SUCCEEDED(hr) && i < 3; ++i) {
        D3D12MA::POOL_DESC pool = {};
        pool.HeapProperties.Type = D3D12_HEAP_TYPE_DEFAULT;
        pool.HeapFlags = holds(i == 1) | D3D12MA_RECOMMENDED_HEAP_FLAGS;
        pool.BlockSize = block;
        hr = made.allocator->CreatePool(&pool, &made.pools[i]);
    }
    if (SUCCEEDED(hr) && ram_blocks > 0) {
        const D3D12_CPU_PAGE_PROPERTY ways[2] = {D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE, D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE};
        for (int w = 0; w < 2 && !made.pools[3]; ++w) {
            D3D12_HEAP_PROPERTIES props = {};
            props.Type = D3D12_HEAP_TYPE_CUSTOM;
            props.CPUPageProperty = ways[w];
            props.MemoryPoolPreference = D3D12_MEMORY_POOL_L0;
            if (!ram_takes(device, props)) continue;
            D3D12MA::POOL_DESC pool = {};
            pool.HeapProperties = props;
            pool.HeapFlags = holds(0) | D3D12MA_RECOMMENDED_HEAP_FLAGS;
            pool.BlockSize = block;
            pool.MaxBlockCount = ram_blocks;
            if (SUCCEEDED(made.allocator->CreatePool(&pool, &made.pools[3]))) *ram_way = (UINT32)(w + 1);
        }
    }
    if (FAILED(hr)) {
        for (D3D12MA::Pool* pool : made.pools)
            if (pool) pool->Release();
        if (made.allocator) made.allocator->Release();
        delete all;
        return hr;
    }
    *heaps = all;
    return S_OK;
}

// The most a texture takes at the default alignment for the small alignment to be asked for it.
// The host allows 4 KiB for a texture whose most detailed level is 64 KiB at most, and such a
// texture with all its levels takes under 128 KiB; the device says whether one asked is allowed.
static const UINT64 SMALL_MOST = 128 << 10;

// DirectX-Headers exposes the COM return buffer explicitly on Windows GNU.
static D3D12_RESOURCE_ALLOCATION_INFO allocation_info(ID3D12Device* device, const D3D12_RESOURCE_DESC* desc) {
#if defined(_MSC_VER) || !defined(_WIN32)
    return device->GetResourceAllocationInfo(0, 1, desc);
#else
    D3D12_RESOURCE_ALLOCATION_INFO info;
    return *device->GetResourceAllocationInfo(&info, 0, 1, desc);
#endif
}

// What `desc` takes placed on 4 KiB, where that is allowed and is less than `whole` (what it takes
// at the default alignment): `desc` then names that alignment, as the placed texture's description
// must. Not for a target (the host allows those only the default) nor a texture of several samples.
// A host that cannot place on 4 KiB answers with the default alignment, with a size made larger so
// that it can align the texture itself (vkd3d-proton, where the driver wants more), or with no
// size: each leaves `desc` as it was.
static bool on_4k(ID3D12Device* device, D3D12_RESOURCE_DESC* desc, D3D12_RESOURCE_ALLOCATION_INFO* whole) {
    if (whole->SizeInBytes > SMALL_MOST || desc->Alignment != 0 || desc->SampleDesc.Count != 1 ||
        desc->Layout != D3D12_TEXTURE_LAYOUT_UNKNOWN || desc->Dimension == D3D12_RESOURCE_DIMENSION_BUFFER ||
        (desc->Flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)))
        return false;
    desc->Alignment = D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT;
    const D3D12_RESOURCE_ALLOCATION_INFO on = allocation_info(device, desc);
    if (on.SizeInBytes != UINT64_MAX && on.Alignment == D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT &&
        on.SizeInBytes < whole->SizeInBytes) {
        *whole = on;
        return true;
    }
    desc->Alignment = 0;
    return false;
}

// A texture of `desc` in `state`, placed in a piece of `info`'s size and alignment (what the device
// answered for `desc`) of a heap, of the pool of the textures on 4 KiB with `on_small`; `how` as
// `darner_d3d12ma_texture`'s, without the 4.
static HRESULT place(Heaps* heaps, ID3D12Device* device, const D3D12_RESOURCE_DESC* desc,
                     const D3D12_RESOURCE_ALLOCATION_INFO* info, bool on_small, D3D12_RESOURCE_STATES state, BOOL grow,
                     ID3D12Resource** texture, UINT32* how) {
    *texture = nullptr;
    *how = 0;
    const int target = (desc->Flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)) != 0;
    D3D12MA::Allocation* allocation = nullptr;
    int pool = -1;
    HRESULT hr;
    if (info->SizeInBytes > heaps->block) {
        D3D12MA::ALLOCATION_DESC own = {};
        own.HeapType = D3D12_HEAP_TYPE_DEFAULT;
        own.ExtraHeapFlags = holds(target);
        own.Flags = D3D12MA::ALLOCATION_FLAG_COMMITTED;
        hr = heaps->allocator->AllocateMemory(&own, info, &allocation);
        *how = 2;
    } else {
        D3D12MA::ALLOCATION_DESC in = {};
        pool = on_small ? 2 : target;
        in.CustomPool = heaps->pools[pool];
        in.Flags = grow ? D3D12MA::ALLOCATION_FLAG_NONE : D3D12MA::ALLOCATION_FLAG_NEVER_ALLOCATE;
        hr = heaps->allocator->AllocateMemory(&in, info, &allocation);
        // (One that shaders write stays on the card: `rrb::texture_heap`.)
        const bool written = (desc->Flags & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS) != 0;
        if (FAILED(hr) && !grow && !target && !written && heaps->pools[3]) {
            // Reverse ReBAR: no room in the card's heaps and no new one may be made: the PC's memory.
            D3D12MA::ALLOCATION_DESC ram = {};
            ram.CustomPool = heaps->pools[3];
            hr = heaps->allocator->AllocateMemory(&ram, info, &allocation);
            if (SUCCEEDED(hr)) {
                *how = 8;
                pool = 3;
            }
        }
        if (FAILED(hr) && !grow) {
            in.Flags = D3D12MA::ALLOCATION_FLAG_NONE;
            hr = heaps->allocator->AllocateMemory(&in, info, &allocation);
            *how = 1;
        }
    }
    if (FAILED(hr)) return hr;
    Piece* const piece = piece_for(heaps, allocation, pool);
    if (!piece) return E_OUTOFMEMORY;
    return made_at(device, piece, desc, state, texture);
}

// A texture of `asked` in `state`, placed in a piece of a heap; `bytes` is the piece's size. With
// `grow` its pool may make a heap for it; without, it is placed in the heaps there are, and only
// where none has room is a heap made all the same (`how` 1: the texture is needed). A texture
// larger than a heap gets a heap of its own (`how` 2). `how` has 4 added for a texture placed on
// 4 KiB, and `saved` is what that took less than the default alignment would have. A texture the
// device said it places on 4 KiB and then does not is placed at the default alignment.
extern "C" HRESULT darner_d3d12ma_texture(Heaps* heaps, ID3D12Device* device, const D3D12_RESOURCE_DESC* asked,
                                           D3D12_RESOURCE_STATES state, BOOL grow, ID3D12Resource** texture,
                                           UINT64* bytes, UINT32* how, UINT64* saved) {
    *texture = nullptr;
    *how = 0;
    *saved = 0;
    D3D12_RESOURCE_DESC desc = *asked;
    const D3D12_RESOURCE_ALLOCATION_INFO whole = allocation_info(device, &desc);
    if (whole.SizeInBytes == UINT64_MAX) return E_INVALIDARG;
    D3D12_RESOURCE_ALLOCATION_INFO info = whole;
    if (on_4k(device, &desc, &info)) {
        *bytes = info.SizeInBytes;
        if (SUCCEEDED(place(heaps, device, &desc, &info, true, state, grow, texture, how))) {
            *how += 4;
            *saved = whole.SizeInBytes - info.SizeInBytes;
            return S_OK;
        }
        desc.Alignment = 0;
    }
    *bytes = whole.SizeInBytes;
    return place(heaps, device, &desc, &whole, false, state, grow, texture, how);
}

// The bytes of the allocator's heaps of the card's own memory, and those of them in pieces taken (the
// allocator's own counts; no pass over its heaps).
extern "C" void darner_d3d12ma_bytes(Heaps* heaps, UINT64* all, UINT64* taken) {
    D3D12MA::Budget own = {};
    heaps->allocator->GetBudget(&own, nullptr);
    *all = own.Stats.BlockBytes;
    *taken = own.Stats.AllocationBytes;
}

// The pools' heaps: their count and bytes (a pass over them, for a line said now and then). What
// `darner_d3d12ma_bytes` counts beyond these bytes is in heaps of one texture.
extern "C" void darner_d3d12ma_blocks(Heaps* heaps, UINT64* count, UINT64* bytes) {
    *count = 0;
    *bytes = 0;
    for (int i = 0; i < 3; ++i) {
        D3D12MA::Pool* pool = heaps->pools[i];
        D3D12MA::Statistics s = {};
        pool->GetStatistics(&s);
        *count += s.BlockCount;
        *bytes += s.BlockBytes;
    }
}

// RRB's pool: its heaps' count and bytes and the bytes in pieces taken (zeros when it is off).
extern "C" void darner_d3d12ma_ram(Heaps* heaps, UINT64* count, UINT64* bytes, UINT64* taken) {
    *count = 0;
    *bytes = 0;
    *taken = 0;
    if (!heaps->pools[3]) return;
    D3D12MA::Statistics s = {};
    heaps->pools[3]->GetStatistics(&s);
    *count = s.BlockCount;
    *bytes = s.BlockBytes;
    *taken = s.AllocationBytes;
}

// The heap `texture`'s piece lies in, as a number; 0: a heap of its own, the PC's memory, a target's,
// or not placed here.
extern "C" UINT64 darner_d3d12ma_heap_of(ID3D12Resource* texture) {
    Piece* piece = piece_of(texture);
    if (!piece) return 0;
    const UINT64 heap = moves(piece->pool) ? reinterpret_cast<UINT64>(piece->heap) : 0;
    piece->Release();
    return heap;
}

// The heaps that hold at most `most` thousandths of their size, least first, at most `cap` of them:
// those of a pool whose other heaps have room (`free`, the bytes of all such room).
extern "C" void darner_d3d12ma_sparse(Heaps* heaps, UINT64 most, UINT64* sparse, UINT64 cap, UINT64* count, UINT64* free) {
    *count = 0;
    *free = 0;
    try {
        struct Found {
            UINT64 taken, heap;
            int pool;
        };
        std::vector<Found> found;
        UINT64 room[4] = {};
        {
            std::lock_guard<std::mutex> g(heaps->lock);
            for (const auto& [heap, held] : heaps->taken) {
                if (!moves(held.pool)) continue;
                if (held.taken * 1000 <= heaps->block * most)
                    found.push_back({held.taken, reinterpret_cast<UINT64>(heap), held.pool});
                else
                    room[held.pool] += heaps->block - (std::min)(held.taken, heaps->block);
            }
        }
        std::sort(found.begin(), found.end(), [](const Found& a, const Found& b) {
            return a.taken != b.taken ? a.taken < b.taken : a.heap < b.heap;
        });
        *free = room[0] + room[2];
        for (const Found& f : found)
            if (room[f.pool] != 0 && *count < cap) sparse[(*count)++] = f.heap;
    } catch (...) {
        *count = 0;
        *free = 0;
    }
}

// A texture like `old` (its description and pool) in `state`, in the free space of a heap there is
// that holds more than `old`'s: no heap is made for it. `old` is left as it is. E_FAIL: no such place.
extern "C" HRESULT darner_d3d12ma_relocate(Heaps* heaps, ID3D12Device* device, ID3D12Resource* old,
                                           D3D12_RESOURCE_STATES state, ID3D12Resource** texture, UINT64* bytes) {
    *texture = nullptr;
    *bytes = 0;
    Piece* from = piece_of(old);
    if (!from) return E_FAIL;
    const int pool = from->pool;
    ID3D12Heap* const old_heap = from->heap;
    from->Release();
    if (!moves(pool)) return E_FAIL;
#if defined(_MSC_VER) || !defined(_WIN32)
    const D3D12_RESOURCE_DESC desc = old->GetDesc();
#else
    D3D12_RESOURCE_DESC desc;
    old->GetDesc(&desc);
#endif
    const D3D12_RESOURCE_ALLOCATION_INFO info = allocation_info(device, &desc);
    if (info.SizeInBytes == UINT64_MAX || info.SizeInBytes == 0) return E_FAIL;
    D3D12MA::ALLOCATION_DESC in = {};
    in.CustomPool = heaps->pools[pool];
    in.Flags = D3D12MA::ALLOCATION_FLAG_NEVER_ALLOCATE;
    D3D12MA::Allocation* allocation = nullptr;
    const HRESULT hr = heaps->allocator->AllocateMemory(&in, &info, &allocation);
    if (FAILED(hr)) return hr;
    bool fuller = false;
    if (allocation->GetHeap() != old_heap) {
        std::lock_guard<std::mutex> g(heaps->lock);
        const auto there = heaps->taken.find(allocation->GetHeap());
        const auto here = heaps->taken.find(old_heap);
        fuller = there != heaps->taken.end() && here != heaps->taken.end() && there->second.taken > here->second.taken;
    }
    if (!fuller) {
        allocation->Release();
        return E_FAIL;
    }
    const UINT64 size = allocation->GetSize();
    Piece* const piece = piece_for(heaps, allocation, pool);
    if (!piece) return E_OUTOFMEMORY;
    const HRESULT placed = made_at(device, piece, &desc, state, texture);
    if (SUCCEEDED(placed)) *bytes = size;
    return placed;
}
