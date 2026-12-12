// Read-only in-game NGX capture DLL (diagnostic build).
//
// Loaded into the game, it hooks the engine's NVSDK_NGX_*_EvaluateFeature
// imports and logs the colour / depth / motion-vector resources and parameter
// values the game actually hands to its own upscaler. That is the contract our
// helper has to reproduce when it creates NGX feature 18 itself.
//
// SAFETY: this build is strictly read-only. It never copies pixels, never
// touches a game image layout, never emits a barrier and never uses the game's
// command list. It only reads pointers, small structs and D3D12 resource
// descriptions. The guide-copy experiments and their SHM protocol-v23 regions
// deliberately do not exist here; nothing in this file writes to SHM.
#include <windows.h>
#include <psapi.h>
#include <d3d12.h>
#include <dxgi.h>
#include <cstdio>
#include <cstring>
#include <cstdint>
#include <cstdlib>

namespace {

const char* kLogPath = "Z:\\tmp\\dlssnr-capture.log";

void Log(const char* fmt, ...) {
    FILE* f = fopen(kLogPath, "a");
    if (!f) return;
    va_list ap;
    va_start(ap, fmt);
    vfprintf(f, fmt, ap);
    va_end(ap);
    fputc('\n', f);
    fclose(f);
}

#ifndef CAPTURE_BUILD_STAMP
#define CAPTURE_BUILD_STAMP "unknown"
#endif
#ifndef CAPTURE_BUILD_HASH
#define CAPTURE_BUILD_HASH "unknown"
#endif

static void LogBanner() {
    Log("=== dlssnr read-only capture build %s hash %s pid=%lu ===", CAPTURE_BUILD_STAMP,
        CAPTURE_BUILD_HASH, (unsigned long)GetCurrentProcessId());
    Log("[cfg] log-only: no pixel copies, no barriers, no SHM writes, no game state changes");
    Log("[cfg] log path %s", kLogPath);
}

// Get(void**) is vtable slot 8 on the driver's parameter block; the ULL setter is slot 1.
template <typename T>
bool GetPtr(void* params, const char* name, T*& out) {
    if (!params) return false;
    void** vt = *reinterpret_cast<void***>(params);
    if (!vt || !vt[8]) return false;
    using GetFn = int(__cdecl*)(void*, const char*, void**);
    void* raw = nullptr;
    int r = reinterpret_cast<GetFn>(vt[8])(params, name, &raw);
    if (r != 1 || !raw) return false;
    out = reinterpret_cast<T*>(raw);
    return true;
}

// ---------------------------------------------------------------------------------------------
// Safe inspection of pointers handed to us by NGX. We validate readability before dereferencing;
// the two possible D3D12 representations are an ID3D12Resource* or a small struct whose first
// field is that pointer (the Vulkan resource struct has the same leading-pointer shape).
// ---------------------------------------------------------------------------------------------

static bool Readable(const void* p, size_t n) {
    if (!p) return false;
    MEMORY_BASIC_INFORMATION mbi{};
    if (!VirtualQuery(p, &mbi, sizeof(mbi))) return false;
    if (mbi.State != MEM_COMMIT) return false;
    const DWORD allowed = PAGE_READONLY | PAGE_READWRITE | PAGE_EXECUTE_READ |
                          PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY;
    if (!(mbi.Protect & allowed)) return false;
    const uintptr_t off = (uintptr_t)p - (uintptr_t)mbi.BaseAddress;
    return off <= mbi.RegionSize && n <= mbi.RegionSize - off;
}

static bool Executable(const void* p) {
    if (!p) return false;
    MEMORY_BASIC_INFORMATION mbi{};
    if (!VirtualQuery(p, &mbi, sizeof(mbi))) return false;
    return mbi.State == MEM_COMMIT &&
           !!(mbi.Protect & (PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE |
                             PAGE_EXECUTE_WRITECOPY));
}

static bool LooksLikeCom(const void* p) {
    if (!Readable(p, sizeof(void*))) return false;
    const void* vt = *reinterpret_cast<void* const*>(p);
    if (!Readable(vt, 3 * sizeof(void*))) return false;
    auto* slots = static_cast<void* const*>(vt);
    return Executable(slots[0]) && Executable(slots[1]) && Executable(slots[2]);
}

static void LogWords(const char* name, const void* p, size_t count = 6) {
    if (!Readable(p, count * sizeof(uint64_t))) {
        Log("  %s: words unreadable", name);
        return;
    }
    const auto* w = static_cast<const uint64_t*>(p);
    Log("  %s: first words: %016llx %016llx %016llx %016llx", name,
        (unsigned long long)w[0], (unsigned long long)w[1],
        (unsigned long long)w[2], (unsigned long long)w[3]);
}

struct D3D12Guess {
    void* raw = nullptr;
    ID3D12Resource* resource = nullptr;
    int how = 0;  // 1: raw is the resource, 2: raw->first pointer is the resource
};

static D3D12Guess ResolveD3D12(void* raw) {
    D3D12Guess g;
    g.raw = raw;
    if (!raw) return g;
    if (!LooksLikeCom(raw)) {
        LogWords("param", raw);
        Log("  param %p does not look like a COM object", raw);
        return g;
    }
    // A resource's first word is its vtable (data, with executable slots). A resource *struct*'s
    // first word is the resource itself, which also passes LooksLikeCom. Distinguish the two.
    void* inner = *reinterpret_cast<void**>(raw);
    if (LooksLikeCom(inner)) {
        g.resource = static_cast<ID3D12Resource*>(inner);
        g.how = 2;
        LogWords("param struct", raw);
    } else {
        g.resource = static_cast<ID3D12Resource*>(raw);
        g.how = 1;
    }
    return g;
}

static void LogD3D12Resource(const char* name, const D3D12Guess& g) {
    Log("[d3d12] %s raw=%p as=%d resource=%p", name, g.raw, g.how, (void*)g.resource);
    if (!g.resource) return;
    D3D12_RESOURCE_DESC d = g.resource->GetDesc();
    D3D12_HEAP_PROPERTIES hp{};
    D3D12_HEAP_FLAGS hf{};
    HRESULT hhr = g.resource->GetHeapProperties(&hp, &hf);
    ID3D12Device* dev = nullptr;
    HRESULT dhr = g.resource->GetDevice(__uuidof(ID3D12Device), (void**)&dev);
    Log("  desc dim=%d fmt=%d %llux%u layers=%u mips=%u samples=%u/%u layout=%d flags=0x%x "
        "heap=%d(hr=%08lx) dev=%p(hr=%08lx)", (int)d.Dimension, (int)d.Format,
        (unsigned long long)d.Width, d.Height, d.DepthOrArraySize, d.MipLevels,
        d.SampleDesc.Count, d.SampleDesc.Quality, (int)d.Layout, (unsigned)d.Flags,
        SUCCEEDED(hhr) ? (int)hp.Type : -1, (unsigned long)hhr, (void*)dev, (unsigned long)dhr);
    Log("  state: D3D12 exposes no current-state query; no copy is attempted");
    if (dev) dev->Release();
}

using EvalFn = int(__cdecl*)(void*, void*, void*, void*);

struct Hook {
    const char* name;
    void** slot = nullptr;
    EvalFn original = nullptr;
};

Hook g_hooks[] = {
    { "NVSDK_NGX_VULKAN_EvaluateFeature", nullptr, nullptr },
    { "NVSDK_NGX_D3D12_EvaluateFeature", nullptr, nullptr },
    { "NVSDK_NGX_D3D11_EvaluateFeature", nullptr, nullptr },
};

// NVSDK_NGX_Resource_VK: union { ImageViewInfo {ImageView, Image, SubresourceRange, Format,
// Width, Height} }, Type, ReadWrite. Only the fields we need are declared here.
struct ResourceVK {
    void* imageView;
    void* image;
    unsigned char subresource[24];
    int format;
    unsigned width;
    unsigned height;
    int type;
    bool readWrite;
};

void Inspect(void* params, const char* api) {
    ResourceVK *color = nullptr, *depth = nullptr, *mv = nullptr, *out = nullptr;
    GetPtr(params, "DLSSNR.Color", color);
    GetPtr(params, "DLSSNR.Depth", depth);
    GetPtr(params, "DLSSNR.MVec", mv);
    GetPtr(params, "DLSSNR.Output", out);
    Log("[%s] color=%p depth=%p mv=%p out=%p", api,
        (void*)color, (void*)depth, (void*)mv, (void*)out);
    auto dump = [&](const char* n, ResourceVK* r) {
        if (!r) return;
        if (!Readable(r, sizeof(ResourceVK))) {
            Log("  %s: %p unreadable as a resource struct", n, (void*)r);
            return;
        }
        Log("  %s: image=%p view=%p %ux%u fmt=%d rw=%d", n,
            r->imageView, r->image, r->width, r->height, r->format, (int)r->readWrite);
    };
    dump("Color", color);
    dump("Depth", depth);
    dump("MVec", mv);
    dump("Output", out);

    if (std::strcmp(api, "D3D12") == 0) {
        const char* names[] = { "DLSSNR.Color", "DLSSNR.Depth", "DLSSNR.MVec", "DLSSNR.Output" };
        void* raw[4] = {};
        for (int i = 0; i < 4; ++i) {
            GetPtr(params, names[i], raw[i]);
            LogD3D12Resource(names[i], ResolveD3D12(raw[i]));
        }
    }
    // The Vulkan path stays diagnostic-only: borrowing vkd3d-managed images from another queue
    // lost the device in the layer's guide experiment. This DLL never copies either way.
}

int Hooked(void* cmd, void* handle, void* params, void* cb, const char* api, EvalFn orig) {
    static volatile long guard = 0;
    if (InterlockedExchange(&guard, 1) == 0) {
        Inspect(params, api);
        InterlockedExchange(&guard, 0);
    }
    return orig ? orig(cmd, handle, params, cb) : 0;
}

int __cdecl HookedVk(void* c, void* h, void* p, void* cb) { return Hooked(c, h, p, cb, "Vk", g_hooks[0].original); }
int __cdecl HookedD3D12(void* c, void* h, void* p, void* cb) { return Hooked(c, h, p, cb, "D3D12", g_hooks[1].original); }
int __cdecl HookedD3D11(void* c, void* h, void* p, void* cb) { return Hooked(c, h, p, cb, "D3D11", g_hooks[2].original); }

// WWM imports no NGX symbols: it resolves them (and Streamline's slEvaluateFeature)
// through GetProcAddress. Log those resolutions. We deliberately do NOT wrap the
// returned pointers: several snippets resolve the same entry point, and a single
// global wrapper would forward to the wrong DLL. Only the direct-import hooks
// above wrap calls, where the original pointer is unambiguous.
using GetProcAddressFn = FARPROC(WINAPI*)(HMODULE, LPCSTR);
static GetProcAddressFn g_realGetProcAddress = nullptr;
static void** g_getProcSlots[64] = {};
static uint32_t g_getProcCount = 0;

static bool ContainsNoCase(const char* text, const char* needle) {
    if (!text || !needle) return false;
    for (; *text; ++text) {
        const char* a = text;
        const char* b = needle;
        while (*a && *b && (*a | 0x20) == (*b | 0x20)) { ++a; ++b; }
        if (!*b) return true;
    }
    return false;
}

static FARPROC WINAPI HookedGetProcAddress(HMODULE mod, LPCSTR name) {
    FARPROC p = g_realGetProcAddress ? g_realGetProcAddress(mod, name) : nullptr;
    if (name && p) {
        if (ContainsNoCase(name, "evaluate") || ContainsNoCase(name, "ngx") ||
            ContainsNoCase(name, "sl") || ContainsNoCase(name, "nr")) {
            Log("[gpa] %s -> %p", name, (void*)p);
        }
    }
    return p;
}

void** FindImport(HMODULE mod, const char* functionName) {
    if (!mod) return nullptr;
    auto* base = reinterpret_cast<unsigned char*>(mod);
    auto* dos = reinterpret_cast<IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE) return nullptr;
    auto* nt = reinterpret_cast<IMAGE_NT_HEADERS64*>(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE) return nullptr;
    auto& dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    if (!dir.VirtualAddress || !dir.Size) return nullptr;
    auto* desc = reinterpret_cast<IMAGE_IMPORT_DESCRIPTOR*>(base + dir.VirtualAddress);
    for (; desc->Name && desc->FirstThunk; ++desc) {
        auto* names = reinterpret_cast<IMAGE_THUNK_DATA64*>(base + desc->OriginalFirstThunk);
        auto* addrs = reinterpret_cast<IMAGE_THUNK_DATA64*>(base + desc->FirstThunk);
        for (; names->u1.AddressOfData; ++names, ++addrs) {
            if (IMAGE_SNAP_BY_ORDINAL64(names->u1.Ordinal)) continue;
            auto* imp = reinterpret_cast<IMAGE_IMPORT_BY_NAME*>(base + names->u1.AddressOfData);
            if (std::strcmp(imp->Name, functionName) == 0)
                return reinterpret_cast<void**>(&addrs->u1.Function);
        }
    }
    return nullptr;
}

void InstallHooks(HMODULE mod) {
    if (!mod) return;
    for (uint32_t i = 0; i < 3; ++i) {
        if (g_hooks[i].slot) continue;
        void** slot = FindImport(mod, g_hooks[i].name);
        if (!slot || !*slot) continue;
        DWORD old = 0;
        if (!VirtualProtect(slot, sizeof(void*), PAGE_READWRITE, &old)) continue;
        void* replacement = i == 0 ? (void*)&HookedVk
                          : i == 1 ? (void*)&HookedD3D12 : (void*)&HookedD3D11;
        void* orig = InterlockedExchangePointer(reinterpret_cast<void* volatile*>(slot), replacement);
        VirtualProtect(slot, sizeof(void*), old, &old);
        if (orig && orig != replacement) {
            g_hooks[i].original = reinterpret_cast<EvalFn>(orig);
            g_hooks[i].slot = slot;
            Log("hooked %s at %p -> %p", g_hooks[i].name, (void*)slot, orig);
        }
    }

    // Dynamic resolution: each module has its own GetProcAddress import slot.
    // WWM resolves NGX / Streamline through these rather than importing them.
    void** slot = FindImport(mod, "GetProcAddress");
    if (!slot || !*slot || *slot == (void*)&HookedGetProcAddress) return;
    for (uint32_t i = 0; i < g_getProcCount; ++i) if (g_getProcSlots[i] == slot) return;
    DWORD old = 0;
    if (!VirtualProtect(slot, sizeof(void*), PAGE_READWRITE, &old)) return;
    void* orig = InterlockedExchangePointer(
        reinterpret_cast<void* volatile*>(slot), (void*)&HookedGetProcAddress);
    VirtualProtect(slot, sizeof(void*), old, &old);
    if (orig && orig != (void*)&HookedGetProcAddress) {
        if (!g_realGetProcAddress) g_realGetProcAddress = reinterpret_cast<GetProcAddressFn>(orig);
        if (g_getProcCount < 64) g_getProcSlots[g_getProcCount++] = slot;
        Log("hooked GetProcAddress at %p -> %p", (void*)slot, orig);
    }
}

DWORD WINAPI Worker(LPVOID) {
    // DllMain holds the loader lock while it starts this thread. Calling into PSAPI or touching
    // imports from inside that window deadlocks the loader (observed as a 60-second
    // loader_section wait in the Proton log). Let DLL initialization finish first.
    Sleep(1500);
    for (int pass = 0; pass < 600; ++pass) {  // ~60 s of module scanning
        HMODULE mods[512];
        DWORD needed = 0;
        if (EnumProcessModules(GetCurrentProcess(), mods, sizeof(mods), &needed)) {
            for (DWORD i = 0; i < needed / sizeof(HMODULE); ++i) InstallHooks(mods[i]);
        }
        Sleep(100);
    }
    Log("capture worker finished");
    return 0;
}

}  // namespace

void StartCapture() {
    LogBanner();
    CloseHandle(CreateThread(nullptr, 0, Worker, nullptr, 0, nullptr));
}

#ifndef CAPTURE_NO_DLLMAIN
BOOL APIENTRY DllMain(HMODULE h, DWORD reason, LPVOID) {
    if (reason == DLL_PROCESS_ATTACH) {
        DisableThreadLibraryCalls(h);
        StartCapture();
    }
    return TRUE;
}
#endif
