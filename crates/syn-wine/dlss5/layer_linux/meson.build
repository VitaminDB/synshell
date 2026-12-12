layer_sources = files(
  'src/layer.cpp',
  'src/shader_vk.cpp',
  'src/dlssnr_pass.cpp',
  'src/composition.cpp',
  'src/capture.cpp',
  'src/scaler_vk.cpp',
  'src/hotkey.cpp',
  'src/sr_vk.cpp',
)

layer_inc = include_directories('src', '../standalone_runner/third_party', '../third_party/ngx-sdk/include')
layer_args = []
# DLSS Super Resolution: the NGX SDK's Linux loader, 64-bit only. Its symbols stay inside the layer
# (--exclude-libs), so a game that links its own copy keeps it.
ngx_link = []
if host_machine.cpu_family() in ['x86', 'i686']
  if not get_option('layer32')
    error('the 32-bit layer is required for this build target')
  endif
  layer_args += ['-DDLSSNR_LAYER_32']
else
  ngx_link = [meson.current_source_dir() / '../third_party/ngx-sdk/lib/x86_64/libnvsdk_ngx.a',
              '-Wl,--exclude-libs,libnvsdk_ngx.a', '-ldl']
endif

shared_library('VkLayer_NV_dlssnr', layer_sources,
  name_prefix: 'lib',
  include_directories: layer_inc,
  c_args: layer_args + ['-fPIC'],
  cpp_args: layer_args + ['-fPIC'],
  link_args: [
    '-static-libstdc++',
    '-static-libgcc',
    '-Wl,--version-script=' + meson.current_source_dir() / 'dlssnr.map',
    '-Wl,-Bsymbolic',
  ] + ngx_link,
  dependencies: dependency('threads'),
  install: false,
)
