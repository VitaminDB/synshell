// DLSS Super Resolution inside the layer, on the application's own Vulkan device.
//
// A game that picks a display mode smaller than its window gets, under Wine 11, a swapchain of that
// smaller size which the driver stretches on present (VkSwapchainPresentScalingCreateInfoEXT). The
// layer creates the real swapchain at the window's size instead, hands the application images of
// the size it asked for, and on present brings them up with DLSS SR (libnvidia-ngx-dlss.so through
// the NGX SDK's Linux loader) -- or, when the model is not there, with a linear blit, which is what
// the driver's stretch was.
//
// The finished frame carries no camera jitter and no engine motion vectors, so the model runs with
// zero motion and its own history rejection: measured, that is well ahead of the stretch and below
// DLSS inside a game. 64-bit only: the SDK ships no 32-bit loader.
#pragma once

#include "vk_table.h"

#include <cstdint>
#include <string>
#include <vector>

namespace dlssnr {

// One NGX instance per VkDevice.
class SrDevice {
public:
    // Device extensions the model needs, to be added at vkCreateDevice when available.
    static const std::vector<const char*>& WantedDeviceExtensions();
    // The model directory holds a Linux DLSS SR library: worth adding extensions for.
    static bool ModelPresent();

    bool Init(VkInstance instance, VkPhysicalDevice pd, VkDevice device, PFN_vkGetInstanceProcAddr gipa,
              PFN_vkGetDeviceProcAddr gdpa);
    void Shutdown(VkDevice device);
    bool Ready() const { return ready_; }
    const char* Reason() const { return reason_.c_str(); }
    void* Params() const { return params_; }

private:
    bool ready_ = false;
    bool tried_ = false;
    void* params_ = nullptr;  // NVSDK_NGX_Parameter*
    std::string reason_;
};

// One feature and its surfaces per swapchain.
class SrSwapchain {
public:
    SrSwapchain(const DeviceTable* t, const InstanceTable* it, VkPhysicalDevice pd, VkDevice d)
        : t_(t), it_(it), pd_(pd), d_(d) {}
    ~SrSwapchain() { Destroy(); }

    // Builds the zero motion field, depth and the output surface, and (re)creates the feature when
    // a size, the quality or the preset changed. Recorded into cb. False -- use Blit().
    bool Ensure(SrDevice& dev, VkCommandBuffer cb, uint32_t inW, uint32_t inH, uint32_t outW,
                uint32_t outH, VkFormat outFmt, uint32_t preset, bool hdr);
    // src (the application's image, PRESENT_SRC, inW x inH) -> dst (the real swapchain image,
    // outW x outH), left in PRESENT_SRC. srcView is a UNORM-typed view of src.
    bool Record(SrDevice& dev, VkCommandBuffer cb, VkImage src, VkImageView srcView, VkImage dst, bool reset);
    // The fallback: a linear stretch, as the driver did.
    void Blit(VkCommandBuffer cb, VkImage src, uint32_t inW, uint32_t inH, VkImage dst, uint32_t outW,
              uint32_t outH);
    void Destroy();
    const char* Reason() const { return reason_.c_str(); }

private:
    struct Img {
        VkImage image = VK_NULL_HANDLE;
        VkDeviceMemory memory = VK_NULL_HANDLE;
        VkImageView view = VK_NULL_HANDLE;
        VkFormat format = VK_FORMAT_UNDEFINED;
        uint32_t w = 0, h = 0;
    };
    bool MakeImage(Img& img, VkFormat fmt, uint32_t w, uint32_t h, VkImageUsageFlags usage);
    void FreeImage(Img& img);

    const DeviceTable* t_;
    const InstanceTable* it_;
    VkPhysicalDevice pd_;
    VkDevice d_;
    Img out_, mv_, depth_;
    bool guidesCleared_ = false;
    void* feature_ = nullptr;  // NVSDK_NGX_Handle*
    uint32_t inW_ = 0, inH_ = 0, outW_ = 0, outH_ = 0, preset_ = 0;
    bool hdr_ = false;
    bool refused_ = false;
    std::string reason_;
};

// The UNORM twin of an sRGB swapchain format (the model reads and writes encoded values).
VkFormat SrUnormOf(VkFormat f);

}  // namespace dlssnr
