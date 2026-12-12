// DLSS Super Resolution inside the layer. See sr_vk.h.
#include "sr_vk.h"
#include "log.h"

#include <cstdlib>
#include <cstring>
#include <cwchar>
#include <dirent.h>
#include <string>

#ifndef DLSSNR_LAYER_32
#include "nvsdk_ngx_helpers_vk.h"
#endif

namespace dlssnr {

namespace {

std::string ModelDir() {
    if (const char* d = getenv("DLSSNR_BIN_DIR"); d && *d) return d;
    std::string base;
    if (const char* x = getenv("XDG_DATA_HOME"); x && *x) base = x;
    else if (const char* h = getenv("HOME"); h && *h) base = std::string(h) + "/.local/share";
    return base + "/dlssnr/binaries";
}

bool HasLinuxModel(const std::string& dir) {
    DIR* d = opendir(dir.c_str());
    if (!d) return false;
    bool found = false;
    while (dirent* e = readdir(d)) {
        if (!std::strncmp(e->d_name, "libnvidia-ngx-dlss.so.", 22)) { found = true; break; }
    }
    closedir(d);
    return found;
}

#ifndef DLSSNR_LAYER_32
// The ratio picks the mode the model is tuned for; the render subrect carries the exact size.
NVSDK_NGX_PerfQuality_Value ModeFor(uint32_t inW, uint32_t outW) {
    const float r = float(outW) / float(inW ? inW : 1);
    if (r <= 1.05f) return NVSDK_NGX_PerfQuality_Value_DLAA;
    if (r <= 1.55f) return NVSDK_NGX_PerfQuality_Value_MaxQuality;
    if (r <= 1.80f) return NVSDK_NGX_PerfQuality_Value_Balanced;
    if (r <= 2.30f) return NVSDK_NGX_PerfQuality_Value_MaxPerf;
    return NVSDK_NGX_PerfQuality_Value_UltraPerformance;
}
#endif

uint32_t FindMemory(const InstanceTable* it, VkPhysicalDevice pd, uint32_t bits, VkMemoryPropertyFlags want) {
    VkPhysicalDeviceMemoryProperties mp{};
    it->vkGetPhysicalDeviceMemoryProperties(pd, &mp);
    // Plain video memory first: a device-local type that is also host-visible is the small BAR window,
    // and filling it is an out-of-memory long before the card is full.
    for (uint32_t i = 0; i < mp.memoryTypeCount; ++i)
        if ((bits & (1u << i)) && (mp.memoryTypes[i].propertyFlags & want) == want &&
            !(mp.memoryTypes[i].propertyFlags & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT)) return i;
    for (uint32_t i = 0; i < mp.memoryTypeCount; ++i)
        if ((bits & (1u << i)) && (mp.memoryTypes[i].propertyFlags & want) == want) return i;
    return UINT32_MAX;
}

void Barrier(const DeviceTable* t, VkCommandBuffer cb, VkImage img, VkImageLayout from, VkImageLayout to,
             VkAccessFlags srcA, VkAccessFlags dstA, VkPipelineStageFlags srcS, VkPipelineStageFlags dstS) {
    VkImageMemoryBarrier b{};
    b.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER;
    b.srcAccessMask = srcA;
    b.dstAccessMask = dstA;
    b.oldLayout = from;
    b.newLayout = to;
    b.srcQueueFamilyIndex = b.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    b.image = img;
    b.subresourceRange = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 };
    t->vkCmdPipelineBarrier(cb, srcS, dstS, 0, 0, nullptr, 0, nullptr, 1, &b);
}

}  // namespace

VkFormat SrUnormOf(VkFormat f) {
    switch (f) {
        case VK_FORMAT_B8G8R8A8_SRGB: return VK_FORMAT_B8G8R8A8_UNORM;
        case VK_FORMAT_R8G8B8A8_SRGB: return VK_FORMAT_R8G8B8A8_UNORM;
        case VK_FORMAT_A8B8G8R8_SRGB_PACK32: return VK_FORMAT_A8B8G8R8_UNORM_PACK32;
        default: return f;
    }
}

const std::vector<const char*>& SrDevice::WantedDeviceExtensions() {
    static const std::vector<const char*> v = {
        "VK_NVX_binary_import", "VK_NVX_image_view_handle", "VK_KHR_push_descriptor",
        "VK_KHR_buffer_device_address",
    };
    return v;
}

bool SrDevice::ModelPresent() {
#ifdef DLSSNR_LAYER_32
    return false;
#else
    static const bool v = HasLinuxModel(ModelDir());
    return v;
#endif
}

bool SrDevice::Init(VkInstance instance, VkPhysicalDevice pd, VkDevice device, PFN_vkGetInstanceProcAddr gipa,
                    PFN_vkGetDeviceProcAddr gdpa) {
    if (tried_) return ready_;
    tried_ = true;
#ifdef DLSSNR_LAYER_32
    (void)instance; (void)pd; (void)device; (void)gipa; (void)gdpa;
    reason_ = "32-bit layer: no NGX loader";
    return false;
#else
    const std::string dir = ModelDir();
    if (!HasLinuxModel(dir)) {
        reason_ = "no libnvidia-ngx-dlss.so.* in " + dir;
        Log("[sr] %s", reason_.c_str());
        return false;
    }
    std::wstring wdir(dir.begin(), dir.end());  // fallback for a path mbsrtowcs cannot read
    {
        std::mbstate_t st{};
        const char* src = dir.c_str();
        std::vector<wchar_t> buf(dir.size() + 1);
        size_t n = std::mbsrtowcs(buf.data(), &src, buf.size(), &st);
        if (n != size_t(-1)) wdir.assign(buf.data(), n);
    }
    static std::wstring keep;
    keep = wdir;
    static const wchar_t* paths[1];
    paths[0] = keep.c_str();
    NVSDK_NGX_FeatureCommonInfo info{};
    info.PathListInfo.Path = paths;
    info.PathListInfo.Length = 1;
    NVSDK_NGX_Result r = NVSDK_NGX_VULKAN_Init(0x5ec5 /* app id */, keep.c_str(), instance, pd, device, gipa, gdpa,
                                               &info, NVSDK_NGX_Version_API);
    Log("[sr] NVSDK_NGX_VULKAN_Init(%s) -> %#x", dir.c_str(), unsigned(r));
    if (NVSDK_NGX_FAILED(r)) {
        reason_ = "NGX init failed";
        return false;
    }
    NVSDK_NGX_Parameter* p = nullptr;
    r = NVSDK_NGX_VULKAN_GetCapabilityParameters(&p);
    if (NVSDK_NGX_FAILED(r) || !p) {
        reason_ = "NGX parameters";
        NVSDK_NGX_VULKAN_Shutdown1(device);
        return false;
    }
    int avail = 0, needsDriver = 0;
    NVSDK_NGX_Parameter_GetI(p, NVSDK_NGX_Parameter_SuperSampling_Available, &avail);
    NVSDK_NGX_Parameter_GetI(p, NVSDK_NGX_Parameter_SuperSampling_NeedsUpdatedDriver, &needsDriver);
    Log("[sr] SuperSampling available=%d needsUpdatedDriver=%d", avail, needsDriver);
    if (!avail) {
        reason_ = "DLSS SR is not available on this device";
        NVSDK_NGX_VULKAN_DestroyParameters(p);
        NVSDK_NGX_VULKAN_Shutdown1(device);
        return false;
    }
    params_ = p;
    ready_ = true;
    return true;
#endif
}

void SrDevice::Shutdown(VkDevice device) {
#ifndef DLSSNR_LAYER_32
    if (params_) NVSDK_NGX_VULKAN_DestroyParameters(static_cast<NVSDK_NGX_Parameter*>(params_));
    params_ = nullptr;
    if (ready_) NVSDK_NGX_VULKAN_Shutdown1(device);
#else
    (void)device;
#endif
    ready_ = false;
}

bool SrSwapchain::MakeImage(Img& img, VkFormat fmt, uint32_t w, uint32_t h, VkImageUsageFlags usage) {
    FreeImage(img);
    VkImageCreateInfo ci{};
    ci.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO;
    ci.imageType = VK_IMAGE_TYPE_2D;
    ci.format = fmt;
    ci.extent = { w, h, 1 };
    ci.mipLevels = 1;
    ci.arrayLayers = 1;
    ci.samples = VK_SAMPLE_COUNT_1_BIT;
    ci.tiling = VK_IMAGE_TILING_OPTIMAL;
    ci.usage = usage;
    ci.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    VkResult r = t_->vkCreateImage(d_, &ci, nullptr, &img.image);
    if (r != VK_SUCCESS) { Log("[sr] vkCreateImage %ux%u fmt %d usage %#x -> %d", w, h, int(fmt), usage, int(r)); return false; }
    VkMemoryRequirements req{};
    t_->vkGetImageMemoryRequirements(d_, img.image, &req);
    VkMemoryAllocateInfo ai{};
    ai.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
    ai.allocationSize = req.size;
    ai.memoryTypeIndex = FindMemory(it_, pd_, req.memoryTypeBits, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT);
    if (ai.memoryTypeIndex == UINT32_MAX || (r = t_->vkAllocateMemory(d_, &ai, nullptr, &img.memory)) != VK_SUCCESS ||
        (r = t_->vkBindImageMemory(d_, img.image, img.memory, 0)) != VK_SUCCESS) {
        Log("[sr] memory for %ux%u (type %u) -> %d", w, h, ai.memoryTypeIndex, int(r));
        FreeImage(img);
        return false;
    }
    VkImageViewCreateInfo vi{};
    vi.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO;
    vi.image = img.image;
    vi.viewType = VK_IMAGE_VIEW_TYPE_2D;
    vi.format = fmt;
    vi.subresourceRange = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 };
    if ((r = t_->vkCreateImageView(d_, &vi, nullptr, &img.view)) != VK_SUCCESS) {
        Log("[sr] image view %ux%u fmt %d -> %d", w, h, int(fmt), int(r));
        FreeImage(img);
        return false;
    }
    img.format = fmt;
    img.w = w;
    img.h = h;
    return true;
}

void SrSwapchain::FreeImage(Img& img) {
    if (img.view) t_->vkDestroyImageView(d_, img.view, nullptr);
    if (img.image) t_->vkDestroyImage(d_, img.image, nullptr);
    if (img.memory) t_->vkFreeMemory(d_, img.memory, nullptr);
    img = Img{};
}

void SrSwapchain::Destroy() {
#ifndef DLSSNR_LAYER_32
    if (feature_) NVSDK_NGX_VULKAN_ReleaseFeature(static_cast<NVSDK_NGX_Handle*>(feature_));
#endif
    feature_ = nullptr;
    FreeImage(out_);
    FreeImage(mv_);
    FreeImage(depth_);
    guidesCleared_ = false;
}

bool SrSwapchain::Ensure(SrDevice& dev, VkCommandBuffer cb, uint32_t inW, uint32_t inH, uint32_t outW,
                         uint32_t outH, VkFormat outFmt, uint32_t preset, bool hdr) {
#ifdef DLSSNR_LAYER_32
    (void)dev; (void)cb; (void)inW; (void)inH; (void)outW; (void)outH; (void)outFmt; (void)preset; (void)hdr;
    return false;
#else
    if (!dev.Ready()) { reason_ = dev.Reason(); return false; }
    const VkFormat fmt = SrUnormOf(outFmt);
    if (feature_ && inW == inW_ && inH == inH_ && outW == outW_ && outH == outH_ && preset == preset_ &&
        hdr == hdr_ && out_.format == fmt)
        return true;
    if (refused_ && inW == inW_ && inH == inH_ && outW == outW_ && outH == outH_ && preset == preset_) return false;

    // The model writes the answer as a storage image in the swapchain's own channel order, so the
    // copy into the swapchain is a plain copy.
    VkFormatProperties fp{};
    it_->vkGetPhysicalDeviceFormatProperties(pd_, fmt, &fp);
    if (!(fp.optimalTilingFeatures & VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT)) {
        reason_ = "the swapchain format cannot be a storage image";
        refused_ = true;
        inW_ = inW; inH_ = inH; outW_ = outW; outH_ = outH; preset_ = preset;
        Log("[sr] format %d has no storage support; stretching instead", int(fmt));
        return false;
    }
    if (feature_) NVSDK_NGX_VULKAN_ReleaseFeature(static_cast<NVSDK_NGX_Handle*>(feature_));
    feature_ = nullptr;
    if (out_.format != fmt || out_.w != outW || out_.h != outH)
        if (!MakeImage(out_, fmt, outW, outH, VK_IMAGE_USAGE_STORAGE_BIT | VK_IMAGE_USAGE_SAMPLED_BIT |
                                                  VK_IMAGE_USAGE_TRANSFER_SRC_BIT)) {
            reason_ = "output surface";
            return false;
        }
    if (mv_.w != inW || mv_.h != inH) {
        guidesCleared_ = false;
        if (!MakeImage(mv_, VK_FORMAT_R16G16_SFLOAT, inW, inH,
                       VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT) ||
            !MakeImage(depth_, VK_FORMAT_R32_SFLOAT, inW, inH,
                       VK_IMAGE_USAGE_SAMPLED_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT)) {
            reason_ = "guide surfaces";
            return false;
        }
    }

    auto* p = static_cast<NVSDK_NGX_Parameter*>(dev.Params());
    for (const char* k : { NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_DLAA, NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_Quality,
                           NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_Balanced, NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_Performance,
                           NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_UltraPerformance, NVSDK_NGX_Parameter_DLSS_Hint_Render_Preset_UltraQuality })
        NVSDK_NGX_Parameter_SetUI(p, k, preset);
    NVSDK_NGX_DLSS_Create_Params cp{};
    cp.Feature.InWidth = inW;
    cp.Feature.InHeight = inH;
    cp.Feature.InTargetWidth = outW;
    cp.Feature.InTargetHeight = outH;
    cp.Feature.InPerfQualityValue = ModeFor(inW, outW);
    cp.InFeatureCreateFlags = NVSDK_NGX_DLSS_Feature_Flags_MVLowRes | NVSDK_NGX_DLSS_Feature_Flags_AutoExposure |
                              (hdr ? NVSDK_NGX_DLSS_Feature_Flags_IsHDR : 0);
    NVSDK_NGX_Handle* h = nullptr;
    const NVSDK_NGX_Result r = NGX_VULKAN_CREATE_DLSS_EXT(cb, 1, 1, &h, p, &cp);
    Log("[sr] create %ux%u -> %ux%u mode=%d preset=%u hdr=%d -> %#x", inW, inH, outW, outH,
        int(cp.Feature.InPerfQualityValue), preset, int(hdr), unsigned(r));
    inW_ = inW; inH_ = inH; outW_ = outW; outH_ = outH; preset_ = preset; hdr_ = hdr;
    if (NVSDK_NGX_FAILED(r) || !h) {
        reason_ = "the model refused this size";
        refused_ = true;
        return false;
    }
    refused_ = false;
    feature_ = h;
    return true;
#endif
}

bool SrSwapchain::Record(SrDevice& dev, VkCommandBuffer cb, VkImage src, VkImageView srcView, VkImage dst, bool reset) {
#ifdef DLSSNR_LAYER_32
    (void)dev; (void)cb; (void)src; (void)srcView; (void)dst; (void)reset;
    return false;
#else
    if (!feature_) return false;
    const VkPipelineStageFlags all = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
    if (!guidesCleared_) {
        const VkClearColorValue zero{};
        const VkImageSubresourceRange range = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 };
        for (Img* g : { &mv_, &depth_ }) {
            Barrier(t_, cb, g->image, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 0,
                    VK_ACCESS_TRANSFER_WRITE_BIT, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT);
            auto clear = (PFN_vkCmdClearColorImage) t_->next_dpa(d_, "vkCmdClearColorImage");
            if (clear) clear(cb, g->image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, &zero, 1, &range);
            Barrier(t_, cb, g->image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
                    VK_ACCESS_TRANSFER_WRITE_BIT, VK_ACCESS_SHADER_READ_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, all);
        }
        guidesCleared_ = true;
    }
    Barrier(t_, cb, src, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
            VK_ACCESS_MEMORY_WRITE_BIT, VK_ACCESS_SHADER_READ_BIT, all, all);
    Barrier(t_, cb, out_.image, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_GENERAL, 0,
            VK_ACCESS_SHADER_WRITE_BIT | VK_ACCESS_SHADER_READ_BIT, all, all);

    const VkImageSubresourceRange range = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1 };
    NVSDK_NGX_Resource_VK color = NVSDK_NGX_Create_ImageView_Resource_VK(srcView, src, range, SrUnormOf(out_.format), inW_, inH_, false);
    NVSDK_NGX_Resource_VK output = NVSDK_NGX_Create_ImageView_Resource_VK(out_.view, out_.image, range, out_.format, outW_, outH_, true);
    NVSDK_NGX_Resource_VK mv = NVSDK_NGX_Create_ImageView_Resource_VK(mv_.view, mv_.image, range, mv_.format, inW_, inH_, false);
    NVSDK_NGX_Resource_VK depth = NVSDK_NGX_Create_ImageView_Resource_VK(depth_.view, depth_.image, range, depth_.format, inW_, inH_, false);
    NVSDK_NGX_VK_DLSS_Eval_Params ep{};
    ep.Feature.pInColor = &color;
    ep.Feature.pInOutput = &output;
    ep.pInDepth = &depth;
    ep.pInMotionVectors = &mv;
    ep.InJitterOffsetX = 0.0f;
    ep.InJitterOffsetY = 0.0f;
    ep.InMVScaleX = 1.0f;
    ep.InMVScaleY = 1.0f;
    ep.InReset = reset ? 1 : 0;
    ep.InRenderSubrectDimensions = { inW_, inH_ };
    const NVSDK_NGX_Result r = NGX_VULKAN_EVALUATE_DLSS_EXT(cb, static_cast<NVSDK_NGX_Handle*>(feature_),
                                                            static_cast<NVSDK_NGX_Parameter*>(dev.Params()), &ep);
    if (NVSDK_NGX_FAILED(r)) {
        static int n = 0;
        if (n++ < 5) Log("[sr] evaluate -> %#x", unsigned(r));
        Barrier(t_, cb, src, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
                VK_ACCESS_SHADER_READ_BIT, 0, all, all);
        return false;
    }
    // The answer into the swapchain image: same channel order, so a copy.
    Barrier(t_, cb, out_.image, VK_IMAGE_LAYOUT_GENERAL, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
            VK_ACCESS_SHADER_WRITE_BIT, VK_ACCESS_TRANSFER_READ_BIT, all, VK_PIPELINE_STAGE_TRANSFER_BIT);
    Barrier(t_, cb, dst, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 0,
            VK_ACCESS_TRANSFER_WRITE_BIT, all, VK_PIPELINE_STAGE_TRANSFER_BIT);
    VkImageCopy c{};
    c.srcSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 };
    c.dstSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 };
    c.extent = { outW_, outH_, 1 };
    t_->vkCmdCopyImage(cb, out_.image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, dst, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &c);
    Barrier(t_, cb, dst, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
            VK_ACCESS_TRANSFER_WRITE_BIT, 0, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT);
    Barrier(t_, cb, src, VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
            VK_ACCESS_SHADER_READ_BIT, 0, all, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT);
    return true;
#endif
}

void SrSwapchain::Blit(VkCommandBuffer cb, VkImage src, uint32_t inW, uint32_t inH, VkImage dst, uint32_t outW,
                       uint32_t outH) {
    const VkPipelineStageFlags all = VK_PIPELINE_STAGE_ALL_COMMANDS_BIT;
    Barrier(t_, cb, src, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
            VK_ACCESS_MEMORY_WRITE_BIT, VK_ACCESS_TRANSFER_READ_BIT, all, VK_PIPELINE_STAGE_TRANSFER_BIT);
    Barrier(t_, cb, dst, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 0,
            VK_ACCESS_TRANSFER_WRITE_BIT, all, VK_PIPELINE_STAGE_TRANSFER_BIT);
    VkImageBlit b{};
    b.srcSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 };
    b.dstSubresource = { VK_IMAGE_ASPECT_COLOR_BIT, 0, 0, 1 };
    b.srcOffsets[1] = { int32_t(inW), int32_t(inH), 1 };
    b.dstOffsets[1] = { int32_t(outW), int32_t(outH), 1 };
    t_->vkCmdBlitImage(cb, src, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, dst, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &b,
                       VK_FILTER_LINEAR);
    Barrier(t_, cb, dst, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
            VK_ACCESS_TRANSFER_WRITE_BIT, 0, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT);
    Barrier(t_, cb, src, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
            VK_ACCESS_TRANSFER_READ_BIT, 0, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT);
}

}  // namespace dlssnr
