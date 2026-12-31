Patched from crates.io blade-graphics 0.7.1 for the opt-in GPU video textures (`#190`):

- `src/vulkan/{init,mod}.rs`: enable `VK_KHR_external_semaphore`/`_fd` when the adapter
  supports it, create/export opaque-FD Vulkan semaphores (`ExternalSemaphore`), and destroy
  them.
- `src/vulkan/mod.rs`: `CommandEncoder::wait_external_semaphore` and
  `signal_external_semaphore` add binary semaphore waits/signals to the frame's queue submit.
  GPUI waits for the producer's semaphore before sampling a new video frame and signals the
  slot's return semaphore after that frame; the GL producer waits for the return signal before
  overwriting the slot.
- `src/vulkan/mod.rs`: `CommandEncoder::acquire_external_texture` and
  `release_external_texture` record `VK_QUEUE_FAMILY_EXTERNAL` ownership-transfer barriers
  (`GENERAL` layout on both sides, fragment-shader read access) so Blade takes exclusive
  ownership of the external video image before sampling and releases it back to OpenGL before
  signaling the reuse semaphore.
- `src/vulkan/init.rs`, `src/vulkan/mod.rs`: `Context::physical_device_uuid` reports the
  adapter's `VkPhysicalDeviceIDProperties.device_uuid`, so the EGL producer picks the same GPU.
- `src/vulkan/resource.rs`: external allocations are declared dedicated
  (`VkMemoryDedicatedAllocateInfo`) to the image or buffer they back, and
  `texture_allocation_offset` reports the texture's offset within its allocation so importers
  do not assume it starts at zero. External allocations query imported FD memory-type bits and
  select a compatible device-local (or host-visible for host imports) non-lazy memory type.
