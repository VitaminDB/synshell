// Ported from standalone_runner/main.cpp (verified Feature-18 Vulkan sequence):
//   IAT spoof  :283-365   guarded calls :741-774   param helpers :248-266
//   core init  :892-936   params        :938-1006  snippet init  :1008-1033
//   create     :1035-1061 eval params  :1063-1142  teardown      :1199-1213
#include "ngx_snippet.h"
#include <vector>
#include "guard.h"
#include "logging.h"
#include "ngx_param.h"
#include <chrono>
#include <cmath>
#include <cstdlib>
#include <cstring>

namespace dlssnr {

HMODULE g_layerModule = nullptr;

// ---------------------------------------------------------------------------
// Caller-identity spoof: IAT hook of KERNEL32!GetModuleFileNameW inside the
// snippet/core modules so they see "nvngx.dll" as the caller.
// ---------------------------------------------------------------------------
static DWORD WINAPI SpoofedGetModuleFileNameW(HMODULE module, LPWSTR filename, DWORD size) noexcept {
    if (module == g_layerModule) {
        static constexpr wchar_t AUTHORIZED_CALLER[] = L"nvngx.dll";
        constexpr DWORD LEN = ARRAYSIZE(AUTHORIZED_CALLER) - 1;
        if (!filename || !size) { SetLastError(ERROR_INSUFFICIENT_BUFFER); return 0; }
        if (size <= LEN) {
            if (size > 1) std::memcpy(filename, AUTHORIZED_CALLER, (size - 1) * sizeof(wchar_t));
            filename[size - 1] = L'\0';
            SetLastError(ERROR_INSUFFICIENT_BUFFER);
            return size;
        }
        std::memcpy(filename, AUTHORIZED_CALLER, sizeof(AUTHORIZED_CALLER));
        return LEN;
    }
    extern decltype(&GetModuleFileNameW) g_realGetModuleFileNameW;
    if (g_realGetModuleFileNameW) return g_realGetModuleFileNameW(module, filename, size);
    SetLastError(ERROR_INVALID_FUNCTION);
    return 0;
}
decltype(&GetModuleFileNameW) g_realGetModuleFileNameW = nullptr;

struct SpoofState { void** slot = nullptr; decltype(&GetModuleFileNameW) orig = nullptr; };
static SpoofState g_snippetSpoof, g_coreSpoof;

static void** FindImportedFunctionSlot(HMODULE module, const char* functionName) noexcept {
    if (!module || !functionName) return nullptr;
    auto* base = reinterpret_cast<std::byte*>(module);
    const auto* dos = reinterpret_cast<const IMAGE_DOS_HEADER*>(base);
    if (dos->e_magic != IMAGE_DOS_SIGNATURE || dos->e_lfanew <= 0) return nullptr;
    const auto* nt = reinterpret_cast<const IMAGE_NT_HEADERS64*>(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE ||
        nt->OptionalHeader.Magic != IMAGE_NT_OPTIONAL_HDR64_MAGIC) return nullptr;
    const auto& dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    if (!dir.VirtualAddress || !dir.Size || dir.VirtualAddress >= nt->OptionalHeader.SizeOfImage)
        return nullptr;
    auto* desc = reinterpret_cast<IMAGE_IMPORT_DESCRIPTOR*>(base + dir.VirtualAddress);
    const auto* descEnd = reinterpret_cast<const IMAGE_IMPORT_DESCRIPTOR*>(base + dir.VirtualAddress + dir.Size);
    for (; desc < descEnd && desc->Name; ++desc) {
        if (desc->Name >= nt->OptionalHeader.SizeOfImage) continue;
        const char* lib = reinterpret_cast<const char*>(base + desc->Name);
        if (_stricmp(lib, "KERNEL32.dll") != 0 &&
            _stricmp(lib, "api-ms-win-core-libraryloader-l1-2-0.dll") != 0 &&
            _stricmp(lib, "api-ms-win-core-libraryloader-l1-1-0.dll") != 0) continue;
        if (!desc->OriginalFirstThunk || !desc->FirstThunk) continue;
        auto* nameThunk = reinterpret_cast<IMAGE_THUNK_DATA64*>(base + desc->OriginalFirstThunk);
        auto* addrThunk = reinterpret_cast<IMAGE_THUNK_DATA64*>(base + desc->FirstThunk);
        for (; nameThunk->u1.AddressOfData; ++nameThunk, ++addrThunk) {
            if (IMAGE_SNAP_BY_ORDINAL64(nameThunk->u1.Ordinal)) continue;
            const uint32_t rva = static_cast<uint32_t>(nameThunk->u1.AddressOfData);
            if (rva >= nt->OptionalHeader.SizeOfImage) return nullptr;
            const auto* imp = reinterpret_cast<const IMAGE_IMPORT_BY_NAME*>(base + rva);
            if (std::strcmp(reinterpret_cast<const char*>(imp->Name), functionName) == 0)
                return reinterpret_cast<void**>(&addrThunk->u1.Function);
        }
    }
    return nullptr;
}

static bool InstallCallerSpoof(HMODULE module, SpoofState& state) {
    state.slot = FindImportedFunctionSlot(module, "GetModuleFileNameW");
    if (!state.slot) { Log("[spoof] module %p has no GetModuleFileNameW import", (void*)module); return false; }
    DWORD old = 0;
    if (!VirtualProtect(state.slot, sizeof(void*), PAGE_READWRITE, &old)) {
        Log("[spoof] VirtualProtect failed (%lu)", GetLastError()); return false;
    }
    state.orig = reinterpret_cast<decltype(state.orig)>(
        InterlockedExchangePointer(reinterpret_cast<void* volatile*>(state.slot),
                                   reinterpret_cast<void*>(&SpoofedGetModuleFileNameW)));
    VirtualProtect(state.slot, sizeof(void*), old, &old);
    FlushInstructionCache(GetCurrentProcess(), state.slot, sizeof(void*));
    if (!state.orig) { Log("[spoof] original import was null"); return false; }
    g_realGetModuleFileNameW = state.orig;
    Log("[spoof] GetModuleFileNameW IAT hooked at %p (module %p)", (void*)state.slot, (void*)module);
    return true;
}

static void RemoveCallerSpoof(SpoofState& state) {
    if (!state.slot || !state.orig) return;
    DWORD old = 0;
    if (VirtualProtect(state.slot, sizeof(void*), PAGE_READWRITE, &old)) {
        InterlockedExchangePointer(reinterpret_cast<void* volatile*>(state.slot),
                                   reinterpret_cast<void*>(state.orig));
        VirtualProtect(state.slot, sizeof(void*), old, &old);
    }
    state = {};
}

// ---------------------------------------------------------------------------
// Param helpers + guarded NGX calls
// ---------------------------------------------------------------------------
static bool ParamSetUI(NVSDK_NGX_Parameter* p, const char* n, unsigned int v, DWORD* seh) {
    Guarded([&] { p->Set(n, v); return true; }, false, seh);
    return *seh == 0;
}
static bool ParamSetULL(NVSDK_NGX_Parameter* p, const char* n, unsigned long long v, DWORD* seh) {
    Guarded([&] { p->Set(n, v); return true; }, false, seh);
    return *seh == 0;
}

// The C++ declaration of NVSDK_NGX_Parameter says Set(float) is at slot 2 and Get(float) at slot
// 14, but the block the driver allocates does not have to follow the header. OptiScaler probes for
// the real slots at runtime for exactly this reason. Our old code wrote every float through the
// declared slot, which the uint self-test never covered: the round trip silently returned 0, all
// model strengths were written into a slot nobody reads, and only Intensity appeared to work
// because the helper uses that value to blend/skip passes on its own.
using SetFloatFn = void (NVSDK_CONV *)(void*, const char*, float);
using GetFloatFn = NVSDK_NGX_Result (NVSDK_CONV *)(void*, const char*, void*);
static int g_floatSetSlot = -1;
static int g_floatGetSlot = -1;

static void** VTable(NVSDK_NGX_Parameter* p) { return *reinterpret_cast<void***>(p); }

// Try one (setter, getter) pair. The getter may belong to a different C++ overload, so give it a
// generously sized buffer and only trust a float that reads back exactly.
static bool ProbeFloatSlot(NVSDK_NGX_Parameter* p, int setSlot, int getSlot, DWORD* seh) {
    constexpr float kProbe = 0.123456f;
    unsigned char raw[16] = {};
    bool ok = false;
    Guarded([&] {
        void** vt = VTable(p);
        if (!vt[setSlot] || !vt[getSlot]) return true;
        reinterpret_cast<SetFloatFn>(vt[setSlot])(p, "__floatprobe", kProbe);
        const NVSDK_NGX_Result r =
            reinterpret_cast<GetFloatFn>(vt[getSlot])(p, "__floatprobe", raw);
        if (NVSDK_NGX_SUCCEED(r)) {
            float back = 0.0f;
            std::memcpy(&back, raw, sizeof(back));
            ok = std::fabs(back - kProbe) < 1e-5f;
        }
        return true;
    }, false, seh);
    return *seh == 0 && ok;
}

// Called once, after the parameter block has been allocated. Falls back to the declared C++
// overloads only if no pair round-trips (the fallback is what OwnParam uses).
static void DiscoverFloatSlots(NVSDK_NGX_Parameter* p) {
    DWORD seh = 0;
    // The NGX block is built by MSVC, which lays the overloads of one name out in reverse:
    // Set void*, ID3D12Resource*, ID3D11Resource*, int, uint, double, float, ull = 0..7 and Get
    // the same = 8..15. The model reads its floats with Get(float), so Set(float) is slot 6. The
    // first pair that merely round-trips is (5, 13) -- double -- which the model never reads:
    // that is how local tone stayed at the model's own value whatever the slider said.
    if (ProbeFloatSlot(p, 6, 14, &seh)) {
        g_floatSetSlot = 6;
        g_floatGetSlot = 14;
    }
    for (int s = 0; s < 8 && g_floatSetSlot < 0; ++s) {
        for (int g = 8; g < 16; ++g) {
            if (ProbeFloatSlot(p, s, g, &seh)) {
                g_floatSetSlot = s;
                g_floatGetSlot = g;
                break;
            }
        }
    }
    Log("[params] float vtable slots: set=%d get=%d (seh=%#x)", g_floatSetSlot, g_floatGetSlot, seh);
}

// Some feature-18 keys must be left at the DLL's own default: writing them through the
// probed slot flips the model into an identity answer. Writing through the declared C++
// overload lands in a slot this DLL ignores, which is exactly what the working 310.8
// build did. Only use this for keys whose default we deliberately want to keep.
static bool ParamSetFDeclared(NVSDK_NGX_Parameter* p, const char* n, float v, DWORD* seh) {
    return Guarded([&] { p->Set(n, v); return true; }, false, seh);
}

static bool ParamSetF(NVSDK_NGX_Parameter* p, const char* n, float v, DWORD* seh) {
    if (g_floatSetSlot >= 0) {
        Guarded([&] {
            reinterpret_cast<SetFloatFn>(VTable(p)[g_floatSetSlot])(p, n, v);
            return true;
        }, false, seh);
    } else {
        Guarded([&] { p->Set(n, v); return true; }, false, seh);
    }
    return *seh == 0;
}
static bool ParamGetUI(NVSDK_NGX_Parameter* p, const char* n, unsigned int* v, DWORD* seh) {
    return Guarded([&] { return NVSDK_NGX_SUCCEED(p->Get(n, v)); }, false, seh);
}
static bool ParamGetF(NVSDK_NGX_Parameter* p, const char* n, float* v, DWORD* seh) {
    if (g_floatGetSlot >= 0) {
        return Guarded([&] {
            unsigned char raw[16] = {};
            const NVSDK_NGX_Result r =
                reinterpret_cast<GetFloatFn>(VTable(p)[g_floatGetSlot])(p, n, raw);
            if (NVSDK_NGX_SUCCEED(r)) std::memcpy(v, raw, sizeof(*v));
            return NVSDK_NGX_SUCCEED(r);
        }, false, seh);
    }
    return Guarded([&] { return NVSDK_NGX_SUCCEED(p->Get(n, v)); }, false, seh);
}

static NVSDK_NGX_Result CallInitExtSafely(FnVkInitExt fn, unsigned long long appId,
    const wchar_t* path, VkInstance instance, VkPhysicalDevice pd, VkDevice device,
    NVSDK_NGX_Version version, DWORD* seh) noexcept {
    return Guarded([&] { return fn(appId, path, instance, pd, device, version, nullptr); },
                   NVSDK_NGX_Result_FAIL_SEH, seh);
}
static NVSDK_NGX_Result CallCreateSafely(FnVkCreateFeature fn, VkCommandBuffer cmd, int feature,
    NVSDK_NGX_Parameter* params, NVSDK_NGX_Handle** handle, DWORD* seh) noexcept {
    return Guarded([&] { return fn(cmd, feature, params, handle); },
                   NVSDK_NGX_Result_FAIL_SEH, seh);
}
static NVSDK_NGX_Result CallEvaluateSafely(FnVkEvaluateFeature fn, VkCommandBuffer cmd,
    const NVSDK_NGX_Handle* handle, const NVSDK_NGX_Parameter* params, DWORD* seh) noexcept {
    return Guarded([&] { return fn(cmd, handle, params, nullptr); },
                   NVSDK_NGX_Result_FAIL_SEH, seh);
}
static NVSDK_NGX_Result CallReleaseSafely(FnVkReleaseFeature fn, NVSDK_NGX_Handle* handle, DWORD* seh) noexcept {
    return Guarded([&] { return fn(handle); }, NVSDK_NGX_Result_FAIL_SEH, seh);
}
static NVSDK_NGX_Result CallShutdownSafely(FnVkShutdown1 fn, VkDevice device, DWORD* seh) noexcept {
    return Guarded([&] { return fn(device); }, NVSDK_NGX_Result_FAIL_SEH, seh);
}

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------
static std::wstring ModuleDir() {
    wchar_t path[MAX_PATH];
    GetModuleFileNameW(g_layerModule, path, MAX_PATH);
    std::wstring dir = path;
    auto sep = dir.find_last_of(L"\\/");
    return (sep == std::wstring::npos) ? L"." : dir.substr(0, sep);
}

static bool FileExists(const std::wstring& p) {
    DWORD a = GetFileAttributesW(p.c_str());
    return a != INVALID_FILE_ATTRIBUTES && !(a & FILE_ATTRIBUTE_DIRECTORY);
}

static std::wstring ResolveBinDir() {
    wchar_t env[MAX_PATH];
    if (GetEnvironmentVariableW(L"DLSSNR_BIN_DIR", env, MAX_PATH) > 0 &&
        FileExists(std::wstring(env) + L"\\nvngx_dlssnr.dll"))
        return env;
    std::wstring dir = ModuleDir();
    if (FileExists(dir + L"\\nvngx_dlssnr.dll")) return dir;
    if (FileExists(dir + L"\\binaries\\nvngx_dlssnr.dll")) return dir + L"\\binaries";
    return L"";
}

static void RegisterPeRange(const char* name, HMODULE mod) {
    if (!mod) return;
    auto* dos = reinterpret_cast<IMAGE_DOS_HEADER*>(mod);
    auto* nt = reinterpret_cast<IMAGE_NT_HEADERS*>(reinterpret_cast<uint8_t*>(mod) + dos->e_lfanew);
    RegisterModuleRange(name, (uintptr_t)mod, nt->OptionalHeader.SizeOfImage);
}

// The create contract (extracted_pipeline_notes.md section 4): the raster and the fixed create
// flags. Written before every first-pass build, at init and on every size change after it.
static unsigned int NgxUICorrection();

static void ApplyCreateContract(NgxSnippet& s, uint32_t width, uint32_t height, bool wantHdr) {
    DWORD seh = 0;
    bool ps = true;
    ps &= ParamSetUI(s.params, "DLSSNR.Width", width, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.Height", height, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.InputWidth", width, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.InputHeight", height, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.OutputWidth", width, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.OutputHeight", height, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.Output.Width", width, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.Output.Height", height, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.Upscaling", 0u, &seh);
    ps &= ParamSetF(s.params, "DLSSNR.Scale", 1.0f, &seh);
    ps &= ParamSetF(s.params, "DLSSNR.ScalingRatio", 1.0f, &seh);
    ps &= ParamSetULL(s.params, "DLSSNRComputeScalingRatioCallback",
                      (unsigned long long)(void*)&ScalingRatioCallback, &seh);
    // The original model in 310.9 is preset 1; preset 0 selects the new FP8 model.
    // NgxSetCreateTuning writes the effective value again just before CreateFeature.
    ps &= ParamSetUI(s.params, "DLSSNR.Hint.Render.Preset", 0u, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.Enabled", 1u, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.UICorrection", NgxUICorrection(), &seh);
    ps &= ParamSetUI(s.params, "Width", width, &seh);
    ps &= ParamSetUI(s.params, "Height", height, &seh);
    ps &= ParamSetUI(s.params, "PerfQualityValue", 3u, &seh);  // Balanced
    ps &= ParamSetUI(s.params, "CreationNodeMask", 1u, &seh);
    ps &= ParamSetUI(s.params, "VisibilityNodeMask", 1u, &seh);
    ps &= ParamSetUI(s.params, "NVSDK_NGX_Parameter_PerfQualityValue", 3u, &seh);
    ps &= ParamSetUI(s.params, "NVSDK_NGX_Parameter_CreationNodeMask", 1u, &seh);
    ps &= ParamSetUI(s.params, "NVSDK_NGX_Parameter_VisibilityNodeMask", 1u, &seh);

    // Create flags: auto-exposure keeps adaptation state in the DLL so it survives
    // normal dynamic lighting without host-side resets. The DoSharpening bit is kept
    // for parity with DLSS SR, but nvngx_dlssnr.dll exposes no sharpening parameter,
    // so it does nothing here; the layer applies the GUI's Sharpness setting itself.
    unsigned int createFlags = NVSDK_NGX_DLSS_Feature_Flags_DoSharpening |
                               NVSDK_NGX_DLSS_Feature_Flags_AutoExposure;
    if (wantHdr) createFlags |= NVSDK_NGX_DLSS_Feature_Flags_IsHDR;
    ps &= ParamSetUI(s.params, "Feature_Flags", createFlags, &seh);
    ps &= ParamSetUI(s.params, "NVSDK_NGX_Parameter_Feature_Flags", createFlags, &seh);

    // Non-destructive exposure: identity pre-exposure/exposure-scale (never
    // re-pinned per frame) + SDR tonemapped hint unless the HDR path is asked
    // for and the snippet's feature flags advertise HDR.
    ps &= ParamSetF(s.params, "InPreExposure", 1.0f, &seh);
    ps &= ParamSetF(s.params, "InExposureScale", 1.0f, &seh);
    ps &= ParamSetF(s.params, "NVSDK_NGX_Parameter_PreExposure", 1.0f, &seh);
    ps &= ParamSetF(s.params, "NVSDK_NGX_Parameter_ExposureScale", 1.0f, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.AutoExposure", 1u, &seh);
    Log("[params] create contract set: %s (seh=%#x) flags=%#x hdr=%d",
        ps ? "ok" : "FAILED", seh, createFlags, int(wantHdr));
}

// ---------------------------------------------------------------------------
// NGX identity is a property of the installed DLL, not of a particular game.
// 310.8 (~166 MB) uses the generic app id / API 14 / UICorrection=0 contract the
// published profiles were calibrated on. 310.9 (~266 MB) needs the WWM app id /
// API 15 / UICorrection=1 contract that OptiScaler also uses. Detect from the
// installed file size and leave explicit overrides for unusual setups.
// ---------------------------------------------------------------------------
struct NgxContract {
    unsigned long long appId = 0x0876232Cull;  // generic / 310.8
    NVSDK_NGX_Version api = NVSDK_NGX_Version_API_14;
    unsigned int uiCorrection = 0u;
    bool model3109 = false;
};
static NgxContract g_contract;

static void InitNgxContract(const std::wstring& binDir) {
    g_contract = NgxContract{};

    const std::wstring dll = binDir + L"\\nvngx_dlssnr.dll";
    WIN32_FILE_ATTRIBUTE_DATA attrs{};
    if (GetFileAttributesExW(dll.c_str(), GetFileExInfoStandard, &attrs)) {
        const unsigned long long bytes =
            (static_cast<unsigned long long>(attrs.nFileSizeHigh) << 32) | attrs.nFileSizeLow;
        if (bytes >= 200ull * 1024ull * 1024ull) {  // 310.9 ~266 MB, 310.8 ~166 MB
            g_contract.appId = DLSSNR_SIGNED_SNIPPET_APPLICATION_ID;
            g_contract.api = NVSDK_NGX_Version_API_15;
            g_contract.uiCorrection = 1u;
            g_contract.model3109 = true;
        }
        Log("[ngx] nvngx_dlssnr.dll %.0f MB -> %s contract",
            double(bytes) / 1000000.0, g_contract.model3109 ? "310.9/WWM" : "310.8/generic");
    }

    char v[32] = {};
    // One-line preset for testing one model version with the other's contract.
    // "auto" (the default) is the size-based detection above.
    if (GetEnvironmentVariableA("DLSSNR_NGX_CONTRACT", v, sizeof(v)) > 0) {
        if (std::strcmp(v, "generic") == 0) {
            g_contract.appId = 0x0876232Cull;
            g_contract.api = NVSDK_NGX_Version_API_14;
            g_contract.uiCorrection = 0u;
            g_contract.model3109 = false;
        } else if (std::strcmp(v, "wwm") == 0 || std::strcmp(v, "3109") == 0) {
            g_contract.appId = DLSSNR_SIGNED_SNIPPET_APPLICATION_ID;
            g_contract.api = NVSDK_NGX_Version_API_15;
            g_contract.uiCorrection = 1u;
            g_contract.model3109 = true;
        }
    }
    if (GetEnvironmentVariableA("DLSSNR_NGX_APP_ID", v, sizeof(v)) > 0) {
        // 0 is meaningful: public forwarders init the NR snippet with app id 0.
        g_contract.appId = std::strtoull(v, nullptr, 0);
    }
    if (GetEnvironmentVariableA("DLSSNR_NGX_SDK", v, sizeof(v)) > 0) {
        if (std::atoi(v) == 15) g_contract.api = NVSDK_NGX_Version_API_15;
        else if (std::atoi(v) == 14) g_contract.api = NVSDK_NGX_Version_API_14;
        else if (std::atoi(v) == 13) g_contract.api = NVSDK_NGX_Version_API_13;
    }
    if (GetEnvironmentVariableA("DLSSNR_NGX_UICORRECTION", v, sizeof(v)) > 0)
        g_contract.uiCorrection = (v[0] == '0' || v[0] == '\0') ? 0u : 1u;

    Log("[ngx] effective contract: app=%#llx sdk=0x%x uicorrection=%u",
        g_contract.appId, unsigned(g_contract.api), g_contract.uiCorrection);
}

static unsigned long long NgxAppId() { return g_contract.appId; }
static NVSDK_NGX_Version NgxPreferredApi() { return g_contract.api; }
static unsigned int NgxUICorrection() { return g_contract.uiCorrection; }
static bool NgxModelIs3109() { return g_contract.model3109; }

// ---------------------------------------------------------------------------
// Load + init (everything up to and including CreateFeature(18))
// ---------------------------------------------------------------------------
bool NgxLoadAndInit(NgxSnippet& s, VkInstance instance, VkPhysicalDevice pd, VkDevice device,
                    uint32_t width, uint32_t height, VkCommandBuffer recordingCmd,
                    const NgxTuning& tuning, float mvecScaleX, float mvecScaleY) {
    if (s.disabled) return false;
    if (s.initDone && s.snippet && s.params) {
        // Already initialised: only the raster changed. Rebuild pass 0 at the new size.
        Log("[ngx] reusing the initialised snippet for %ux%u", width, height);
        ApplyCreateContract(s, width, height, s.hdrActive);
        NgxSetCreateTuning(s, tuning);
        return NgxCreatePass(s, 0, width, height, recordingCmd);
    }
    s.instance = instance;
    s.physical = pd;
    s.device = device;
    s.binDir = ResolveBinDir();
    if (s.binDir.empty()) { Log("[ngx] nvngx_dlssnr.dll not found (set DLSSNR_BIN_DIR)"); s.disabled = true; return false; }
    Log("[ngx] bin dir: %ls", s.binDir.c_str());
    InitNgxContract(s.binDir);

    s.snippet = LoadLibraryExW((s.binDir + L"\\nvngx_dlssnr.dll").c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    if (!s.snippet) { Log("[ngx] LoadLibrary nvngx_dlssnr.dll failed (%lu)", GetLastError()); s.disabled = true; return false; }
    Log("[ngx] nvngx_dlssnr.dll loaded at %p", (void*)s.snippet);
    RegisterPeRange("nvngx_dlssnr.dll", s.snippet);

    s.initExt = reinterpret_cast<FnVkInitExt>(GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_Init_Ext"));
    s.initExt2 = reinterpret_cast<FnVkInitExt>(GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_Init_Ext2"));
    s.initPlain = reinterpret_cast<FnVkInitExt>(GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_Init"));
    s.createFeature = reinterpret_cast<FnVkCreateFeature>(GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_CreateFeature"));
    s.evaluateFeature = reinterpret_cast<FnVkEvaluateFeature>(GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_EvaluateFeature"));
    s.releaseFeature = reinterpret_cast<FnVkReleaseFeature>(GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_ReleaseFeature"));
    s.shutdown1 = reinterpret_cast<FnVkShutdown1>(GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_Shutdown1"));
    if (!s.createFeature || !s.evaluateFeature || !s.releaseFeature || !s.shutdown1) {
        Log("[ngx] snippet Vulkan exports incomplete (create=%p eval=%p release=%p shutdown=%p)",
            (void*)s.createFeature, (void*)s.evaluateFeature, (void*)s.releaseFeature, (void*)s.shutdown1);
        s.disabled = true; return false;
    }
    Log("[ngx] snippet exports: init=%p create=%p", (void*)s.initExt, (void*)s.createFeature);

    if (!InstallCallerSpoof(s.snippet, g_snippetSpoof)) { s.disabled = true; return false; }

    // NVAPI. The handle is never called into by this code -- nvapi64.dll is loaded only so a snippet
    // that resolves NVAPI by name finds this copy rather than failing -- so when the runner already
    // supplies NVAPI (Proton/DXVK-NVAPI, which the launcher announces with DLSSNR_SKIP_NVAPI) we skip
    // it outright: forcing the vendored nvapi64.dll in there bypasses the DXVK-NVAPI override and
    // faults inside its DllMain. The load is guarded either way, because a bad nvapi64 has to degrade
    // to "no NVAPI", not take the whole helper down -- Guarded() is the only thing standing between a
    // faulting DllMain and an unhandled exception, and the old bare LoadLibraryExW had no such cover.
    wchar_t nvenv[MAX_PATH];
    const bool skipNvapi = GetEnvironmentVariableW(L"DLSSNR_SKIP_NVAPI", nvenv, MAX_PATH) > 0 &&
                           nvenv[0] != L'\0' && nvenv[0] != L'0';
    if (skipNvapi) {
        Log("[ngx] nvapi64.dll load skipped (runner supplies NVAPI)");
    } else {
        DWORD seh2 = 0;
        s.nvapi = Guarded([&] {
            return LoadLibraryExW((s.binDir + L"\\nvapi64.dll").c_str(), nullptr, LOAD_WITH_ALTERED_SEARCH_PATH);
        }, (HMODULE)nullptr, &seh2);
        if (s.nvapi) RegisterPeRange("nvapi64.dll", s.nvapi);
        else Log("[ngx] nvapi64.dll not loaded (seh=%#x); continuing without it", seh2);
    }

    // Core (nvngx.dll): libmgr prerequisite for snippet init; also param allocator. Optional -- the
    // parameter allocator falls back to the snippet's own, then to an in-house implementation. Guarded
    // for the same reason as nvapi64: a faulting DllMain here must degrade, not kill the helper.
    std::wstring corePath = s.binDir + L"\\nvngx.dll";
    if (FileExists(corePath)) {
        DWORD seh2 = 0;
        s.core = Guarded([&] {
            return LoadLibraryExW(corePath.c_str(), nullptr,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
        }, (HMODULE)nullptr, &seh2);
        if (s.core) InstallCallerSpoof(s.core, g_coreSpoof);
        else Log("[core] nvngx.dll load faulted (seh=%#x); continuing without core", seh2);
    }
    if (s.core) {
        const char* projectId = "7c134ab9-9677-4af5-a2b2-bca943350861";
        // The full signature: after the device come the loader entry points, the feature search
        // paths and the SDK version. The model directory has to be among the paths, or the core
        // never finds nvngx_dlss.dll for DLSS Super Resolution.
        typedef NVSDK_NGX_Result (NVSDK_CONV* FnCoreInitWithProjectID)(
            const char*, int, const char*, const wchar_t*,
            VkInstance, VkPhysicalDevice, VkDevice, PFN_vkGetInstanceProcAddr,
            PFN_vkGetDeviceProcAddr, const NVSDK_NGX_FeatureCommonInfo*, NVSDK_NGX_Version);
        typedef NVSDK_NGX_Result (NVSDK_CONV* FnCoreInitExt)(
            unsigned long long, const wchar_t*, VkInstance, VkPhysicalDevice, VkDevice,
            NVSDK_NGX_Version, const NVSDK_NGX_FeatureDiscoveryInfo*);
        auto coreInitProjectID = reinterpret_cast<FnCoreInitWithProjectID>(
            GetProcAddress(s.core, "NVSDK_NGX_VULKAN_Init_with_ProjectID"));
        if (!coreInitProjectID)
            coreInitProjectID = reinterpret_cast<FnCoreInitWithProjectID>(
                GetProcAddress(s.core, "NVSDK_NGX_VULKAN_Init_ProjectID"));
        auto coreInitExt = reinterpret_cast<FnCoreInitExt>(
            GetProcAddress(s.core, "NVSDK_NGX_VULKAN_Init_Ext"));
        bool coreInited = false;
        if (coreInitProjectID) {
            DWORD seh2 = 0;
            NVSDK_NGX_Result r = Guarded([&] {
                static const wchar_t* paths[1];
                paths[0] = s.binDir.c_str();
                static NVSDK_NGX_FeatureCommonInfo info{};
                info.PathListInfo.Path = paths;
                info.PathListInfo.Length = 1;
                return coreInitProjectID(projectId, 3 /*CUSTOM*/, "Magpie-Experimental-0.5.7",
                    s.binDir.c_str(), instance, pd, device, nullptr, nullptr, &info,
                    NgxPreferredApi());
            }, NVSDK_NGX_Result_FAIL_SEH, &seh2);
            Log("[core] VULKAN_Init_with_ProjectID -> %#x seh=%#x", (uint32_t)r, seh2);
            coreInited = NVSDK_NGX_SUCCEED(r);
            s.coreInited = coreInited;
        } else {
            Log("[core] no Init_with_ProjectID export");
        }
        if (!coreInited && coreInitExt) {
            DWORD seh2 = 0;
            NVSDK_NGX_Result r = Guarded([&] {
                return coreInitExt(NgxAppId(), s.binDir.c_str(),
                    instance, pd, device, NgxPreferredApi(), nullptr);
            }, NVSDK_NGX_Result_FAIL_SEH, &seh2);
            Log("[core] VULKAN_Init_Ext -> %#x seh=%#x", (uint32_t)r, seh2);
            coreInited = NVSDK_NGX_SUCCEED(r);
            s.coreInited = coreInited;
        }
        Log("[core] init %s", coreInited ? "OK" : "FAILED (continuing)");
    } else {
        Log("[core] nvngx.dll not loadable");
    }

    // Parameters: DLL allocator preferred (core -> snippet), own 16-slot vtable
    // implementation only as fallback (notes section 4: blocks must come from the
    // matching API family's allocator).
    {
        DWORD seh2 = 0;
        NVSDK_NGX_Result r = NVSDK_NGX_Result_FAIL_Failure;
        if (s.core) {
            auto coreAlloc = reinterpret_cast<FnVkAllocateParameters>(
                GetProcAddress(s.core, "NVSDK_NGX_VULKAN_AllocateParameters"));
            auto coreDestroy = reinterpret_cast<FnVkDestroyParameters>(
                GetProcAddress(s.core, "NVSDK_NGX_VULKAN_DestroyParameters"));
            if (coreAlloc && coreDestroy) {
                r = Guarded([&] { return coreAlloc(&s.params); }, NVSDK_NGX_Result_FAIL_SEH, &seh2);
                Log("[params] core AllocateParameters -> %#x seh=%#x", (uint32_t)r, seh2);
                if (NVSDK_NGX_SUCCEED(r) && s.params) s.paramsDestroy = coreDestroy;
                else s.params = nullptr;
            }
        }
        if (!s.params && s.snippet) {
            auto snipAlloc = reinterpret_cast<FnVkAllocateParameters>(
                GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_AllocateParameters"));
            auto snipDestroy = reinterpret_cast<FnVkDestroyParameters>(
                GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_DestroyParameters"));
            if (snipAlloc) {
                r = Guarded([&] { return snipAlloc(&s.params); }, NVSDK_NGX_Result_FAIL_SEH, &seh2);
                Log("[params] snippet AllocateParameters -> %#x seh=%#x", (uint32_t)r, seh2);
                if (NVSDK_NGX_SUCCEED(r) && s.params) s.paramsDestroy = snipDestroy;
                else s.params = nullptr;
            } else {
                Log("[params] snippet does not export AllocateParameters");
            }
        }
        if (!s.params) {
            s.params = new OwnParam();
            s.ownParams = true;
            Log("[params] using own NVSDK_NGX_Parameter implementation");
        }
    }

    // The reference direct-NGX forwarder (and the game's own snippets, per the in-game capture)
    // call PopulateParameters_Impl before writing their values. Feature 18 reads more from the
    // block than the names we write by hand; an empty block leaves the model with no callbacks
    // and a feature that returns its input unchanged. Fill the DLL's own defaults first, then let
    // the contract/tuning writes below override the fields we care about.
    {
        using FnPopulate = NVSDK_NGX_Result (*)(NVSDK_NGX_Parameter*);
        FnPopulate populate = nullptr;
        if (s.snippet)
            populate = reinterpret_cast<FnPopulate>(
                GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_PopulateParameters_Impl"));
        if (!populate && s.core)
            populate = reinterpret_cast<FnPopulate>(
                GetProcAddress(s.core, "NVSDK_NGX_VULKAN_PopulateParameters_Impl"));
        if (populate) {
            DWORD seh2 = 0;
            NVSDK_NGX_Result r = Guarded([&] { return populate(s.params); },
                                         NVSDK_NGX_Result_FAIL_SEH, &seh2);
            Log("[params] PopulateParameters_Impl -> %#x seh=%#x", (uint32_t)r, seh2);
        } else {
            Log("[params] PopulateParameters_Impl not exported; using hand-written contract only");
        }
    }
    DiscoverFloatSlots(s.params);
    {
        DWORD seh2 = 0;
        bool ok = ParamSetUI(s.params, "__selftest", 0xC0FFEE, &seh2);
        unsigned int back = 0;
        ok = ok && ParamGetUI(s.params, "__selftest", &back, &seh2) && back == 0xC0FFEE;
        Log("[params] round-trip self-test (uint): %s back=%#x (seh=%#x)", ok ? "PASS" : "FAIL",
            back, seh2);
        if (!ok) { s.disabled = true; return false; }

        // OptiScaler found that the driver's parameter block does not keep a float at the slot the
        // public header declares, and probes for the real one. Our uint round trip above proves only
        // that slot; check the float path too, because every model strength is written through it.
        const float probe = 0.123456f;
        float fback = 0.0f;
        bool fok = ParamSetF(s.params, "__floattest", probe, &seh2);
        fok = fok && ParamGetF(s.params, "__floattest", &fback, &seh2);
        Log("[params] round-trip self-test (float): %s sent=%.6f back=%.6f (seh=%#x)",
            fok && std::fabs(fback - probe) < 1e-5f ? "PASS" : "FAIL", probe, fback, seh2);
    }

    const char* hdrEnv = getenv("DLSSNR_HDR");
    const bool wantHdr = s.hdrActive || (hdrEnv && hdrEnv[0] == '1');
    ApplyCreateContract(s, width, height, wantHdr);
    DWORD seh = 0;

    // Snippet Init_Ext: (appId, path, instance, pd, device, version, featureInfo=nullptr)
    NVSDK_NGX_Result initResult = NVSDK_NGX_Result_FAIL_NotInitialized;
    for (NVSDK_NGX_Version ver : { NgxPreferredApi(), NVSDK_NGX_Version_API_14, NVSDK_NGX_Version_API_13 }) {
        if (s.initExt) {
            initResult = CallInitExtSafely(s.initExt, NgxAppId(),
                s.binDir.c_str(), instance, pd, device, ver, &seh);
            Log("[ngx] VULKAN_Init_Ext(ver=0x%x) -> %#x seh=%#x", ver, (uint32_t)initResult, seh);
            if (NVSDK_NGX_SUCCEED(initResult)) break;
        }
        if (!NVSDK_NGX_SUCCEED(initResult) && s.initExt2) {
            initResult = CallInitExtSafely(s.initExt2, NgxAppId(),
                s.binDir.c_str(), instance, pd, device, ver, &seh);
            Log("[ngx] VULKAN_Init_Ext2(ver=0x%x) -> %#x seh=%#x", ver, (uint32_t)initResult, seh);
            if (NVSDK_NGX_SUCCEED(initResult)) break;
        }
        if (!NVSDK_NGX_SUCCEED(initResult) && s.initPlain) {
            initResult = CallInitExtSafely(s.initPlain, NgxAppId(),
                s.binDir.c_str(), instance, pd, device, ver, &seh);
            Log("[ngx] VULKAN_Init(ver=0x%x) -> %#x seh=%#x", ver, (uint32_t)initResult, seh);
            if (NVSDK_NGX_SUCCEED(initResult)) break;
        }
    }
    if (!NVSDK_NGX_SUCCEED(initResult)) {
        Log("[ngx] snippet init failed, disabling layer");
        s.disabled = true;
        return false;
    }
    s.initDone = true;

// Public Vulkan NGX contract: query Feature-18 requirements before create.
    {
        auto reqs2 = reinterpret_cast<FnVkGetFeatureReqs2>(
            GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_GetFeatureRequirements"));
        if (reqs2) {
            DWORD seh2 = 0;
            NVSDK_NGX_FeatureRequirements fr{};
            NVSDK_NGX_Result r = Guarded([&] { return reqs2(instance, pd, &fr); },
                                         NVSDK_NGX_Result_FAIL_SEH, &seh2);
            Log("[reqs] GetFeatureRequirements -> %#x seh=%#x ver=%u.%u flags=%#x minGPU=%u inGPU=%u cs=%u.%u",
                (uint32_t)r, seh2, fr.Version.Major, fr.Version.Minor, fr.FeatureFlags,
                fr.MinGPUMode, fr.InGPUMode, fr.MinCSMajorVersion, fr.MinCSMinorVersion);
            if (NVSDK_NGX_SUCCEED(r)) {
                s.featureFlags = fr.FeatureFlags;
                s.hdrCapable = (fr.FeatureFlags & NVSDK_NGX_DLSS_Feature_Flags_IsHDR) != 0u;
                s.hdrActive = wantHdr && s.hdrCapable;
            }
        }
    }

    // Tonemapping hint now that the snippet's feature flags are known: SDR by default (the input is
    // LDR RGBA8); HDR only when both asked for and advertised.
    {
        DWORD seh2 = 0;
        const bool hdrPath = wantHdr && s.hdrCapable;
        ParamSetUI(s.params, "DLSSNR.Hdr", hdrPath ? 1u : 0u, &seh2);
        ParamSetUI(s.params, "DLSSNR.SDR", hdrPath ? 0u : 1u, &seh2);
        Log("[params] tonemap hint: %s (featureFlags=%#x)", hdrPath ? "HDR" : "SDR", s.featureFlags);
    }

    // Motion units belong to the create contract too: set them before pass 0 is
    // built, so a feature latched at create gets the selected mode as well.
    {
        DWORD seh2 = 0;
        ParamSetF(s.params, "DLSSNR.MVecScaleX", mvecScaleX, &seh2);
        ParamSetF(s.params, "DLSSNR.MVecScaleY", mvecScaleY, &seh2);
        Log("[params] create MVecScaleX=%.6f MVecScaleY=%.6f (seh=%#x)",
            mvecScaleX, mvecScaleY, seh2);
    }

    // Last, so neither the create contract above nor the tonemap hint can overwrite it. Its preset
    // write in particular used to land after everything the caller chose.
    NgxSetCreateTuning(s, tuning);

    bool created = NgxCreatePass(s, 0, width, height, recordingCmd);
    if (!created && s.snippet && s.params) {
        auto reqs = reinterpret_cast<FnVkGetFeatureRequirements>(
            GetProcAddress(s.snippet, "NVSDK_NGX_VULKAN_GetFeatureRequirements"));
        if (reqs) {
            DWORD seh3 = 0;
            NVSDK_NGX_Result r = Guarded([&] { return reqs(instance, pd, s.params); },
                                         NVSDK_NGX_Result_FAIL_SEH, &seh3);
            Log("[diag] GetFeatureRequirements -> %#x seh=%#x", (uint32_t)r, seh3);
            unsigned int avail = 0;
            ParamGetUI(s.params, "DLSSNR.Available", &avail, &seh3);
            Log("[diag] DLSSNR.Available=%u", avail);
        }
    }
    return created;
}

// 310.9 ships two networks behind one key: preset 1 is the original AARDWOLD
// weights also present in 310.8, preset 2 is the smaller FP8 network and is what
// preset 0 (the runtime default) selects. The FP8 network returns an identity
// frame with the synthetic guides this helper supplies, so treat 0 as "automatic"
// and choose the original network on 310.9. 1 and 2 stay explicit choices.
static uint32_t EffectiveRenderPreset(const NgxTuning& t) {
    return (NgxModelIs3109() && t.preset == 0) ? 1u : t.preset;
}

// The keys the model actually has. A scan of nvngx_dlssnr.dll finds 61 DLSSNR.* names and these are
// among them; GlobalToneStrength, PerformanceMode and ModelMask are not, so writing them here only
// made the controls look alive in the log. Global tone is applied by the layer's composition, and
// performance mode / model mask are WWM-side settings with no NGX counterpart.
static bool SetModelTuning(NgxSnippet& s, const NgxTuning& t, bool includePreset, DWORD* seh) {
    bool ok = true;
    if (includePreset) ok &= ParamSetUI(s.params, "DLSSNR.Hint.Render.Preset", EffectiveRenderPreset(t), seh);
    ok &= ParamSetUI(s.params, "DLSSNR.Style", t.style, seh);
    // Intensity stays the model's own: the layer applies it as the blend weight, writing it here too
    // would apply it twice. LocalStructureStrength has no visible effect on 310.x (0, 1 and 2 give
    // the same frame), so it is not written either.
    ok &= ParamSetF(s.params, "DLSSNR.LocalToneStrength", t.localTone, seh);
    // A negative skin structure means "not set": the model keeps its own.
    if (t.skinStructure >= 0.0f) ok &= ParamSetF(s.params, "DLSSNR.SkinStructureStrength", t.skinStructure, seh);
    ok &= ParamSetUI(s.params, "DLSSNR.UseAutoMask", t.autoMask, seh);
    ok &= ParamSetUI(s.params, "DLSSNR.MaskBlendMode", t.maskBlend, seh);
    return ok;
}

void NgxSetCreateTuning(NgxSnippet& s, const NgxTuning& t) {
    if (!s.params) return;
    DWORD seh = 0;
    const bool ok = SetModelTuning(s, t, true, &seh);
    if (!ok) Log("[params] create tuning FAILED (seh=%#x)", seh);
    else
        Log("[params] create tuning: preset=%u (requested=%u) style=%u intensity=%.2f tone=%.2f "
            "structure=%.2f skin=%.2f automask=%u maskblend=%u",
            EffectiveRenderPreset(t), t.preset, t.style, t.intensity, t.localTone,
            t.localStructure, t.skinStructure, t.autoMask, t.maskBlend);
}

void NgxSetEvaluateTuning(NgxSnippet& s, const NgxTuning& t) {
    if (!s.params) return;
    DWORD seh = 0;
    const bool ok = SetModelTuning(s, t, false, &seh);
    if (!ok && Verbose()) Log("[params] evaluate tuning FAILED (seh=%#x)", seh);
}

void NgxReleasePass(NgxSnippet& s, uint32_t pass, VkDevice device) {
    if (pass >= kMaxPasses || !s.features[pass] || !s.releaseFeature) return;
    // Never free under the GPU. The helper submits and fences every evaluate, so waiting on the
    // device here is enough and is cheaper to reason about than parking the handle for N frames.
    (void) device;
    DWORD seh = 0;
    NVSDK_NGX_Result r = CallReleaseSafely(s.releaseFeature, s.features[pass], &seh);
    Log("[ngx] ReleaseFeature pass %u -> %#x seh=%#x", pass, (uint32_t)r, seh);
    s.features[pass] = nullptr;
}

void NgxReleaseAllPasses(NgxSnippet& s, VkDevice device) {
    for (uint32_t i = 0; i < kMaxPasses; ++i) NgxReleasePass(s, i, device);
    s.featureCount = 0;
    s.ready = false;
}

void NgxSetHdr(NgxSnippet& s, bool want) {
    // Raw: the caller decides, the create either succeeds or the helper falls back. Clamping to
    // hdrCapable here would silently swallow the request before init has learned the capability.
    s.hdrActive = want;
}

// The HDR contract, rewritten from s.hdrActive before every create. The create flags and the
// tonemap hint are ordinary string-keyed parameters, so restating them here is exactly what the
// init-time block did once -- and doing it at create is what lets a toggle take effect on the next
// feature build rather than never.
static void ApplyHdrContract(NgxSnippet& s) {
    if (!s.params) return;
    DWORD seh = 0;
    unsigned int flags = NVSDK_NGX_DLSS_Feature_Flags_DoSharpening |
                         NVSDK_NGX_DLSS_Feature_Flags_AutoExposure;
    if (s.hdrActive) flags |= NVSDK_NGX_DLSS_Feature_Flags_IsHDR;
    ParamSetUI(s.params, "Feature_Flags", flags, &seh);
    ParamSetUI(s.params, "NVSDK_NGX_Parameter_Feature_Flags", flags, &seh);
    ParamSetUI(s.params, "DLSSNR.Hdr", s.hdrActive ? 1u : 0u, &seh);
    ParamSetUI(s.params, "DLSSNR.SDR", s.hdrActive ? 0u : 1u, &seh);
}

bool NgxCreatePass(NgxSnippet& s, uint32_t pass, uint32_t width, uint32_t height,
                   VkCommandBuffer recordingCmd) {
    if (s.disabled || !s.params || pass >= kMaxPasses) return false;
    // The layer already refuses to send these, but this is the process that touches the GPU, so it
    // is the one that has to be safe against any client: at 1x1 the model builds happily and the
    // first submit hangs the channel (Xid 109), which kills the game as well as this helper.
    if (width < kMinW || height < kMinH) {
        Log("[ngx] refusing feature at %ux%u: below the %ux%u floor", width, height, kMinW, kMinH);
        return false;
    }
    if (s.features[pass]) return true;

    ApplyHdrContract(s);

    DWORD seh = 0;
    const auto t0 = std::chrono::steady_clock::now();
    NVSDK_NGX_Result createResult = CallCreateSafely(s.createFeature, recordingCmd,
        FEATURE_DLSSNR, s.params, &s.features[pass], &seh);
    const double ms = std::chrono::duration<double, std::milli>(
        std::chrono::steady_clock::now() - t0).count();
    Log("[ngx] VULKAN_CreateFeature(18) pass %u -> %#x seh=%#x handle=%p size=%ux%u in %.0f ms",
        pass, (uint32_t)createResult, seh, (void*)s.features[pass], width, height, ms);
    if (!NVSDK_NGX_SUCCEED(createResult) || !s.features[pass]) {
        s.features[pass] = nullptr;
        // Only the first pass failing is fatal; a later one failing simply caps the chain, which is
        // what a memory ceiling looks like and is not a reason to lose the pass altogether.
        // A failed HDR create is not a dead snippet -- it is the model refusing float input, and
        // the helper answers by rebuilding at 8-bit. Only an SDR create failure is fatal.
        // A model that has already built a feature is not dead: the caller backs off at this raster.
        if (pass == 0 && !s.hdrActive && !s.everCreated) s.disabled = true;
        return false;
    }
    s.featureW = width;
    s.featureH = height;
    s.everCreated = true;
    if (pass + 1 > s.featureCount) s.featureCount = pass + 1;
    s.ready = true;
    if (pass == 0)
        Log("[ngx] STATUS: Feature=18 created=true path=vulkan-snippet size=%ux%u", width, height);
    return true;
}

// ---------------------------------------------------------------------------
// Evaluate parameters (extracted_pipeline_notes.md section 5)
// ---------------------------------------------------------------------------
void NgxSetResources(NgxSnippet& s, const NVSDK_NGX_Resource_VK& color,
                     const NVSDK_NGX_Resource_VK& out, const NVSDK_NGX_Resource_VK& mv,
                     const NVSDK_NGX_Resource_VK& depth, uint32_t width, uint32_t height) {
    if (!s.params) return;
    s.resColor = color; s.resOut = out; s.resMV = mv; s.resDepth = depth;
    DWORD seh = 0;
    Guarded([&] {
        const bool hasDepth = s.resDepth.Resource.ImageViewInfo.ImageView != VK_NULL_HANDLE;
        s.params->Set("DLSSNR.Color", &s.resColor);
        s.params->Set("DLSSNR.Output", &s.resOut);
        s.params->Set("DLSSNR.MVec", &s.resMV);
        s.params->Set("DLSSNR.Depth", hasDepth ? &s.resDepth : (const NVSDK_NGX_Resource_VK*)nullptr);
        s.params->Set("DLSSNR.ControlMask", (const NVSDK_NGX_Resource_VK*)nullptr);
        s.params->Set("DLSSNR.UI", (const NVSDK_NGX_Resource_VK*)nullptr);
        s.params->Set("DLSSNR.UIAlpha", (const NVSDK_NGX_Resource_VK*)nullptr);
        s.params->Set("DLSSNR.Backbuffer", (const NVSDK_NGX_Resource_VK*)nullptr);
        s.params->Set("DLSSNR.BidirectionalDistortionField", (const NVSDK_NGX_Resource_VK*)nullptr);
        s.params->Set("Color", &s.resColor);
        s.params->Set("Output", &s.resOut);
        s.params->Set("Depth", hasDepth ? &s.resDepth : (const NVSDK_NGX_Resource_VK*)nullptr);
        s.params->Set("MotionVectors", &s.resMV);
        s.params->Set("MVec", &s.resMV);
        return true;
    }, false, &seh);

    const char* subrectNames[][4] = {
        { "DLSSNR.ColorSubrectBaseX", "DLSSNR.ColorSubrectBaseY", "DLSSNR.ColorSubrectWidth", "DLSSNR.ColorSubrectHeight" },
        { "DLSSNR.OutputSubrectBaseX", "DLSSNR.OutputSubrectBaseY", "DLSSNR.OutputSubrectWidth", "DLSSNR.OutputSubrectHeight" },
        { "DLSSNR.MVecSubrectBaseX", "DLSSNR.MVecSubrectBaseY", "DLSSNR.MVecSubrectWidth", "DLSSNR.MVecSubrectHeight" },
        { "DLSSNR.DepthSubrectBaseX", "DLSSNR.DepthSubrectBaseY", "DLSSNR.DepthSubrectWidth", "DLSSNR.DepthSubrectHeight" },
    };
    for (auto& n : subrectNames) {
        ParamSetUI(s.params, n[0], 0, &seh);
        ParamSetUI(s.params, n[1], 0, &seh);
        ParamSetUI(s.params, n[2], width, &seh);
        ParamSetUI(s.params, n[3], height, &seh);
    }
    // The motion units come from the selected mode, not from a per-frame constant.
    // Writing 1.0 here used to undo ApplyMotionScale on every evaluate, which made
    // the "Motion units" control do nothing at all.
    bool ps = true;
    ps &= ParamSetF(s.params, "DLSSNR.Jitter.Offset.X", 0.0f, &seh);
    ps &= ParamSetF(s.params, "DLSSNR.Jitter.Offset.Y", 0.0f, &seh);
    ps &= ParamSetF(s.params, "JitterOffsetX", 0.0f, &seh);
    ps &= ParamSetF(s.params, "JitterOffsetY", 0.0f, &seh);
    ps &= ParamSetUI(s.params, "Reset", 1u, &seh);
    ps &= ParamSetF(s.params, "Sharpness", 0.0f, &seh);
    ps &= ParamSetUI(s.params, "Width", width, &seh);
    ps &= ParamSetUI(s.params, "Height", height, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.DepthInverted", 1u, &seh);
    ps &= ParamSetUI(s.params, "DLSS.Indicator.Invert.X.Axis", 0u, &seh);
    ps &= ParamSetUI(s.params, "DLSS.Indicator.Invert.Y.Axis", 0u, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.Enabled", 1u, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.Reset", 1u, &seh);
    ps &= ParamSetUI(s.params, "DLSSNR.UICorrection", NgxUICorrection(), &seh);

    // Style, Intensity, LocalTone, LocalStructure, SkinStructure, UseAutoMask and MaskBlendMode are
    // written by NgxSetEvaluateTuning immediately before each dispatch, with the tuning of the pass
    // being evaluated. They are not constants: writing a fixed set here used to make whichever pass
    // happened to be built next inherit those values, and leaving them out altogether made the
    // running feature ignore slider changes until it happened to be rebuilt. Both halves of the
    // contract are needed -- create time and evaluate time -- which is what the reference Vulkan
    // forwarder does.
    // Read back once per change rather than once per pass per frame: this runs on every evaluate in
    // a multipass chain, and the readback is a diagnostic, not a step.
    unsigned int autoMask = 0;
    float mvecScaleX = 0.0f, mvecScaleY = 0.0f;
    ParamGetUI(s.params, "DLSSNR.UseAutoMask", &autoMask, &seh);
    ParamGetF(s.params, "DLSSNR.MVecScaleX", &mvecScaleX, &seh);
    ParamGetF(s.params, "DLSSNR.MVecScaleY", &mvecScaleY, &seh);
    const bool hasDepthNow = s.resDepth.Resource.ImageViewInfo.ImageView != VK_NULL_HANDLE;
    if (Verbose() || !ps || autoMask != s.loggedAutoMask || mvecScaleX != s.loggedMVecScaleX ||
        mvecScaleY != s.loggedMVecScaleY || hasDepthNow != s.loggedDepthBound) {
        s.loggedAutoMask = autoMask;
        s.loggedMVecScaleX = mvecScaleX;
        s.loggedMVecScaleY = mvecScaleY;
        s.loggedDepthBound = hasDepthNow;
        Log("[params] evaluate contract set: %s (seh=%#x) UseAutoMask=%u MVecScaleX=%.6f MVecScaleY=%.6f depth=%s",
            ps ? "ok" : "FAILED", seh, autoMask, mvecScaleX, mvecScaleY,
            hasDepthNow ? "bound" : "null");
    }
}

void NgxSetReset(NgxSnippet& s, bool reset, bool logValue) {
    if (!s.params) return;
    DWORD seh = 0;
    const bool ok1 = ParamSetUI(s.params, "DLSSNR.Reset", reset ? 1u : 0u, &seh);
    const bool ok2 = ParamSetUI(s.params, "Reset", reset ? 1u : 0u, &seh);
    if (!logValue) return;
    unsigned int back = 0, back2 = 0;
    ParamGetUI(s.params, "DLSSNR.Reset", &back, &seh);
    ParamGetUI(s.params, "Reset", &back2, &seh);
    Log("[params] DLSSNR.Reset(slot11) requested=%u readback=%u alias=%u ok=%d/%d seh=%#x",
        reset ? 1u : 0u, back, back2, int(ok1), int(ok2), seh);
}

void NgxSetMotionScale(NgxSnippet& s, float scaleX, float scaleY) {
    if (!s.params) return;
    DWORD seh = 0;
    ParamSetF(s.params, "DLSSNR.MVecScaleX", scaleX, &seh);
    ParamSetF(s.params, "DLSSNR.MVecScaleY", scaleY, &seh);
    float x = 0.0f, y = 0.0f;
    ParamGetF(s.params, "DLSSNR.MVecScaleX", &x, &seh);
    ParamGetF(s.params, "DLSSNR.MVecScaleY", &y, &seh);
    Log("[params] MVecScaleX=%.6f MVecScaleY=%.6f (seh=%#x)", x, y, seh);
}

void NgxSetSharpness(NgxSnippet& s, float sharpness) {
    if (!s.params) return;
    DWORD seh = 0;
    // Kept so the parameter block reflects the setting, but nvngx_dlssnr.dll has no
    // "Sharpness" input: a scan of its 61 DLSSNR.* names finds none, and unlike the
    // string-keyed block the model never reads this key. The layer applies the GUI's
    // Sharpness as an unsharp mask on the composed frame.
    ParamSetF(s.params, "Sharpness", sharpness, &seh);
    if (Verbose()) {
        float back = 0.0f;
        ParamGetF(s.params, "Sharpness", &back, &seh);
        Log("[params] Sharpness=%.4f readback=%.4f (seh=%#x)", sharpness, back, seh);
    }
}

bool NgxEvaluatePass(NgxSnippet& s, uint32_t pass, VkCommandBuffer recordingCmd) {
    if (s.disabled || !s.ready || pass >= kMaxPasses || !s.features[pass]) return false;
    DWORD seh = 0;
    NVSDK_NGX_Result r =
        CallEvaluateSafely(s.evaluateFeature, recordingCmd, s.features[pass], s.params, &seh);
    if (!NVSDK_NGX_SUCCEED(r)) {
        Log("[ngx] VULKAN_EvaluateFeature -> %#x seh=%#x (disabling)", (uint32_t)r, seh);
        s.disabled = true;
        return false;
    }
    return true;
}

// Teardown order per verified runner: Release -> Shutdown1 -> DestroyParameters
// -> restore IAT -> FreeLibrary.
void NgxTeardown(NgxSnippet& s, VkDevice device) {
    DWORD seh = 0;
    for (uint32_t i = 0; i < kMaxPasses; ++i) {
        if (!s.features[i] || !s.releaseFeature) continue;
        NVSDK_NGX_Result r = CallReleaseSafely(s.releaseFeature, s.features[i], &seh);
        Log("[ngx] ReleaseFeature pass %u -> %#x seh=%#x", i, (uint32_t)r, seh);
        s.features[i] = nullptr;
    }
    s.featureCount = 0;
    if (s.shutdown1) {
        NVSDK_NGX_Result r = CallShutdownSafely(s.shutdown1, device, &seh);
        Log("[ngx] snippet Shutdown1 -> %#x seh=%#x", (uint32_t)r, seh);
    }
    if (s.params) {
        if (s.ownParams) delete static_cast<OwnParam*>(s.params);
        else if (s.paramsDestroy) {
            NVSDK_NGX_Result r = Guarded([&] { return s.paramsDestroy(s.params); },
                                         NVSDK_NGX_Result_FAIL_SEH, &seh);
            Log("[ngx] DestroyParameters -> %#x seh=%#x", (uint32_t)r, seh);
        }
        s.params = nullptr;
        s.paramsDestroy = nullptr;
    }
    RemoveCallerSpoof(g_snippetSpoof);
    RemoveCallerSpoof(g_coreSpoof);
    if (s.core) { FreeLibrary(s.core); s.core = nullptr; }
    if (s.snippet) { FreeLibrary(s.snippet); s.snippet = nullptr; }
    s.ready = false;
    s.initDone = false;
}


// ---------------------------------------------------------------------------
// DLSS Super Resolution through the driver's NGX core (feature 1, nvngx_dlss.dll from the model
// directory). Independent of the neural rendering snippet: its own parameter block and handle.
// ---------------------------------------------------------------------------
namespace {
constexpr int kFeatureSuperSampling = 1;
SpoofState g_srSpoof;
// NVSDK_NGX_PerfQuality_Value
unsigned int SrPerfQuality(uint32_t q) {
    switch (q) {
        case kSrQualityDlaa: return 5;         // DLAA
        case kSrQualityBalanced: return 1;     // Balanced
        case kSrQualityPerformance: return 0;  // MaxPerf
        case kSrQualityUltra: return 3;        // UltraPerformance
        default: return 2;                     // MaxQuality
    }
}
}  // namespace

// The DLSS SR model, loaded straight from the model directory the way the neural rendering
// snippet is: the driver's NGX core under Wine never reports SuperSampling as available.
static bool SrLoad(NgxSnippet& s, NgxSr& sr) {
    if (sr.snippet) return true;
    const std::wstring dll = s.binDir + L"\\nvngx_dlss.dll";
    if (!FileExists(dll)) { sr.noModel = true; return false; }
    sr.noModel = false;
    DWORD seh = 0;
    sr.snippet = Guarded([&] {
        return LoadLibraryExW(dll.c_str(), nullptr,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    }, (HMODULE)nullptr, &seh);
    if (!sr.snippet) {
        snprintf(sr.reason, sizeof(sr.reason), "LoadLibrary nvngx_dlss.dll failed (%lu, seh %#x)",
                 GetLastError(), seh);
        sr.failed = true;
        return false;
    }
    RegisterPeRange("nvngx_dlss.dll", sr.snippet);
    auto initExt = reinterpret_cast<FnVkInitExt>(GetProcAddress(sr.snippet, "NVSDK_NGX_VULKAN_Init_Ext"));
    sr.create = reinterpret_cast<FnVkCreateFeature>(GetProcAddress(sr.snippet, "NVSDK_NGX_VULKAN_CreateFeature"));
    sr.evaluate = reinterpret_cast<FnVkEvaluateFeature>(GetProcAddress(sr.snippet, "NVSDK_NGX_VULKAN_EvaluateFeature"));
    sr.release = reinterpret_cast<FnVkReleaseFeature>(GetProcAddress(sr.snippet, "NVSDK_NGX_VULKAN_ReleaseFeature"));
    if (!initExt || !sr.create || !sr.evaluate || !sr.release) {
        snprintf(sr.reason, sizeof(sr.reason), "nvngx_dlss.dll lacks the Vulkan exports");
        sr.failed = true;
        return false;
    }
    InstallCallerSpoof(sr.snippet, g_srSpoof);
    NVSDK_NGX_Result r = NVSDK_NGX_Result_FAIL_NotInitialized;
    for (NVSDK_NGX_Version ver : { NgxPreferredApi(), NVSDK_NGX_Version_API_14, NVSDK_NGX_Version_API_13 }) {
        r = CallInitExtSafely(initExt, NgxAppId(), s.binDir.c_str(), s.instance, s.physical, s.device, ver, &seh);
        Log("[sr] nvngx_dlss.dll Init_Ext(ver=0x%x) -> %#x seh=%#x", ver, (uint32_t)r, seh);
        if (NVSDK_NGX_SUCCEED(r)) break;
    }
    if (!NVSDK_NGX_SUCCEED(r)) {
        snprintf(sr.reason, sizeof(sr.reason), "DLSS SR init: NGX %#x", (uint32_t)r);
        sr.failed = true;
        return false;
    }
    // Parameters from the core's allocator (the snippet has none of its own), filled with the
    // model's own defaults first.
    if (s.core) {
        auto alloc = reinterpret_cast<FnVkAllocateParameters>(GetProcAddress(s.core, "NVSDK_NGX_VULKAN_AllocateParameters"));
        if (alloc) Guarded([&] { return alloc(&sr.params); }, NVSDK_NGX_Result_FAIL_SEH, &seh);
    }
    if (!sr.params) { sr.params = new OwnParam(); }
    using FnPopulate = NVSDK_NGX_Result (*)(NVSDK_NGX_Parameter*);
    auto populate = reinterpret_cast<FnPopulate>(GetProcAddress(sr.snippet, "NVSDK_NGX_VULKAN_PopulateParameters_Impl"));
    if (populate) {
        r = Guarded([&] { return populate(sr.params); }, NVSDK_NGX_Result_FAIL_SEH, &seh);
        Log("[sr] PopulateParameters -> %#x seh=%#x", (uint32_t)r, seh);
    }
    Log("[sr] nvngx_dlss.dll loaded at %p", (void*)sr.snippet);
    return true;
}

void NgxSrRelease(NgxSnippet& s, NgxSr& sr) {
    (void)s;
    if (sr.feature && sr.release) {
        DWORD seh = 0;
        Guarded([&] { return sr.release(sr.feature); }, NVSDK_NGX_Result_FAIL_SEH, &seh);
    }
    sr.feature = nullptr;
    sr.inW = sr.inH = sr.outW = sr.outH = 0;
}

bool NgxSrEnsure(NgxSnippet& s, NgxSr& sr, VkCommandBuffer cmd, uint32_t inW, uint32_t inH,
                 uint32_t outW, uint32_t outH, uint32_t quality, uint32_t preset, bool hdr) {
    if (sr.failed) return false;
    if (sr.feature && sr.inW == inW && sr.inH == inH && sr.outW == outW && sr.outH == outH &&
        sr.quality == quality && sr.preset == preset && sr.hdr == hdr)
        return true;
    if (!SrLoad(s, sr)) return false;
    NgxSrRelease(s, sr);
    DWORD seh = 0;
    bool ps = true;
    ps &= ParamSetUI(sr.params, "Width", inW, &seh);
    ps &= ParamSetUI(sr.params, "Height", inH, &seh);
    ps &= ParamSetUI(sr.params, "OutWidth", outW, &seh);
    ps &= ParamSetUI(sr.params, "OutHeight", outH, &seh);
    ps &= ParamSetUI(sr.params, "PerfQualityValue", SrPerfQuality(quality), &seh);
    ps &= ParamSetUI(sr.params, "RTXValue", 0u, &seh);
    ps &= ParamSetUI(sr.params, "CreationNodeMask", 1u, &seh);
    ps &= ParamSetUI(sr.params, "VisibilityNodeMask", 1u, &seh);
    ps &= ParamSetUI(sr.params, "DLSS.Enable.Output.Subrects", 0u, &seh);
    // The motion field is estimated at the input raster; there is no camera jitter; exposure is
    // left to the model.
    unsigned int flags = (1u << 1) /*MVLowRes*/ | (1u << 6) /*AutoExposure*/;
    if (hdr) flags |= (1u << 0) /*IsHDR*/;
    ps &= ParamSetUI(sr.params, "DLSS.Feature.Create.Flags", flags, &seh);
    for (const char* k : { "DLSS.Hint.Render.Preset.DLAA", "DLSS.Hint.Render.Preset.Quality",
                           "DLSS.Hint.Render.Preset.Balanced", "DLSS.Hint.Render.Preset.Performance",
                           "DLSS.Hint.Render.Preset.UltraPerformance", "DLSS.Hint.Render.Preset.UltraQuality" })
        ps &= ParamSetUI(sr.params, k, preset, &seh);

    NVSDK_NGX_Result r = Guarded([&] {
        return sr.create(cmd, kFeatureSuperSampling, sr.params, &sr.feature);
    }, NVSDK_NGX_Result_FAIL_SEH, &seh);
    Log("[sr] CreateFeature(SuperSampling) %ux%u -> %ux%u quality=%u preset=%u hdr=%d -> %#x seh=%#x params=%s",
        inW, inH, outW, outH, quality, preset, int(hdr), (uint32_t)r, seh, ps ? "ok" : "FAILED");
    if (!NVSDK_NGX_SUCCEED(r) || !sr.feature) {
        sr.feature = nullptr;
        snprintf(sr.reason, sizeof(sr.reason), "DLSS SR refused: NGX %#x", (uint32_t)r);
        return false;
    }
    sr.inW = inW; sr.inH = inH; sr.outW = outW; sr.outH = outH;
    sr.quality = quality; sr.preset = preset; sr.hdr = hdr;
    sr.reason[0] = '\0';
    return true;
}

// SR floats go through the declared Set(float): the probed slot fits the neural rendering block,
// and nvngx_dlss.dll reads its floats with the plain Get(float) -- through the slot they read as 0,
// which silently zeroed the motion-vector scale and the jitter.
// The real NGX vtable (MSVC lays out overloads of one name in reverse): Set void*, ID3D12Resource*,
// ID3D11Resource*, int, uint, double, float, ull = slots 0..7; Get in the same order = 8..15.
constexpr int kSetFloatSlot = 6, kGetFloatSlot = 14;
static void SrSetF(NVSDK_NGX_Parameter* p, const char* n, float v, DWORD* seh) {
    Guarded([&] { reinterpret_cast<SetFloatFn>(VTable(p)[kSetFloatSlot])(p, n, v); return true; }, false, seh);
}
static float SrGetF(NVSDK_NGX_Parameter* p, const char* n, DWORD* seh) {
    float v = -999.0f;
    Guarded([&] { return reinterpret_cast<GetFloatFn>(VTable(p)[kGetFloatSlot])(p, n, &v); },
            NVSDK_NGX_Result_FAIL_SEH, seh);
    return v;
}

bool NgxSrEvaluate(NgxSnippet& s, NgxSr& sr, VkCommandBuffer cmd, const NVSDK_NGX_Resource_VK& color,
                   const NVSDK_NGX_Resource_VK& out, const NVSDK_NGX_Resource_VK& mv,
                   const NVSDK_NGX_Resource_VK& depth, float mvScaleX, float mvScaleY, bool reset) {
    (void)s;
    if (!sr.feature || !sr.params || !sr.evaluate) return false;
    sr.resColor = color; sr.resOut = out; sr.resMV = mv; sr.resDepth = depth;
    DWORD seh = 0;
    Guarded([&] {
        sr.params->Set("Color", &sr.resColor);
        sr.params->Set("Output", &sr.resOut);
        sr.params->Set("MotionVectors", &sr.resMV);
        sr.params->Set("Depth", &sr.resDepth);
        return true;
    }, false, &seh);
    // DLSSNR_SR_TEST_JITTER=±1: a Halton(2,3) jitter for synthetic test sequences rendered with the
    // same offsets (the probe example); the sign picks the convention.
    float jx = 0.0f, jy = 0.0f;
    {
        char jv[8] = {};
        if (GetEnvironmentVariableA("DLSSNR_SR_TEST_JITTER", jv, sizeof(jv))) {
            const float sign = jv[0] == '-' ? -1.0f : 1.0f;
            const auto halton = [](uint32_t i, uint32_t b) { float f = 1, r = 0; while (i) { f /= b; r += f * (i % b); i /= b; } return r; };
            const uint32_t k = (sr.frame % 32) + 1;
            jx = sign * (halton(k, 2) - 0.5f);
            jy = sign * (halton(k, 3) - 0.5f);
        }
        ++sr.frame;
    }
    SrSetF(sr.params, "Jitter.Offset.X", jx, &seh);
    SrSetF(sr.params, "Jitter.Offset.Y", jy, &seh);
    SrSetF(sr.params, "MV.Scale.X", mvScaleX, &seh);
    SrSetF(sr.params, "MV.Scale.Y", mvScaleY, &seh);
    SrSetF(sr.params, "Sharpness", 0.0f, &seh);
    SrSetF(sr.params, "DLSS.Pre.Exposure", 1.0f, &seh);
    SrSetF(sr.params, "DLSS.Exposure.Scale", 1.0f, &seh);
    ParamSetUI(sr.params, "Reset", reset ? 1u : 0u, &seh);
    {
        static int logged = 0;
        if (logged++ < 3) {
            float bx = -1, by = -1;
            bx = SrGetF(sr.params, "MV.Scale.X", &seh);
            by = SrGetF(sr.params, "MV.Scale.Y", &seh);
            void* mvp = nullptr;
            Guarded([&] { return sr.params->Get("MotionVectors", &mvp); }, NVSDK_NGX_Result_FAIL_SEH, &seh);
            Log("[sr] readback MV.Scale=%.3f,%.3f (sent %.3f,%.3f) MotionVectors=%p (ours %p) floatSlot=%d",
                bx, by, mvScaleX, mvScaleY, mvp, (void*)&sr.resMV, g_floatSetSlot);
        }
    }
    ParamSetUI(sr.params, "DLSS.Render.Subrect.Dimensions.Width", sr.inW, &seh);
    ParamSetUI(sr.params, "DLSS.Render.Subrect.Dimensions.Height", sr.inH, &seh);
    NVSDK_NGX_Result r = Guarded([&] {
        return sr.evaluate(cmd, sr.feature, sr.params, nullptr);
    }, NVSDK_NGX_Result_FAIL_SEH, &seh);
    if (!NVSDK_NGX_SUCCEED(r)) {
        static int logged = 0;
        if (logged++ < 5) Log("[sr] EvaluateFeature -> %#x seh=%#x", (uint32_t)r, seh);
        snprintf(sr.reason, sizeof(sr.reason), "DLSS SR evaluate: NGX %#x", (uint32_t)r);
        return false;
    }
    return true;
}

// The instance and device extensions the NGX core wants for its features (DLSS SR included): asked
// before the helper builds its device, from the core in the model directory.
void NgxRequiredExtensions(std::vector<std::string>& instanceExts, std::vector<std::string>& deviceExts) {
    const std::wstring dir = ResolveBinDir();
    if (dir.empty()) return;
    HMODULE core = LoadLibraryExW((dir + L"\\nvngx.dll").c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    if (!core) { Log("[sr] nvngx.dll not loadable for RequiredExtensions"); return; }
    using FnReq = NVSDK_NGX_Result (NVSDK_CONV*)(unsigned int*, const char***, unsigned int*, const char***);
    auto req = reinterpret_cast<FnReq>(GetProcAddress(core, "NVSDK_NGX_VULKAN_RequiredExtensions"));
    if (!req) { Log("[sr] no NVSDK_NGX_VULKAN_RequiredExtensions"); return; }
    unsigned int ni = 0, nd = 0;
    const char** ie = nullptr;
    const char** de = nullptr;
    DWORD seh = 0;
    NVSDK_NGX_Result r = Guarded([&] { return req(&ni, &ie, &nd, &de); }, NVSDK_NGX_Result_FAIL_SEH, &seh);
    Log("[sr] RequiredExtensions -> %#x seh=%#x instance=%u device=%u", (uint32_t)r, seh, ni, nd);
    if (!NVSDK_NGX_SUCCEED(r)) return;
    for (unsigned int i = 0; i < ni && ie; ++i) if (ie[i]) { instanceExts.emplace_back(ie[i]); Log("[sr]   instance %s", ie[i]); }
    for (unsigned int i = 0; i < nd && de; ++i) if (de[i]) { deviceExts.emplace_back(de[i]); Log("[sr]   device %s", de[i]); }
}
}  // namespace dlssnr
