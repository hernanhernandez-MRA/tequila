//! Which cards there are, and what each says about itself.
//!
//! One instance, no device: enough to name the cards, their versions and the answers in
//! [`Facts`]. Making a device (queues, features turned on, the swapchain) is the next step of
//! `docs/vulkan-route-plan.md` §5.1 and does not belong here yet.

use ash::vk;

use crate::can::{Can, Facts};

/// One card as Vulkan sees it.
#[derive(Clone, Debug)]
pub struct Card {
    pub name: String,
    /// `apiVersion`, as the card reports it (`1.4.368` prints as such).
    pub api: u32,
    /// `driverVersion`, in the vendor's own numbering.
    pub driver: u32,
    pub vendor: u32,
    pub device: u32,
    pub uuid: [u8; 16],
    pub kind: vk::PhysicalDeviceType,
    pub facts: Facts,
    pub can: Can,
}

impl Card {
    /// `1.4.368`, the way `vulkaninfo` prints it.
    pub fn api_text(&self) -> String {
        format!(
            "{}.{}.{}",
            vk::api_version_major(self.api),
            vk::api_version_minor(self.api),
            vk::api_version_patch(self.api)
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no Vulkan loader: {0}")]
    Load(#[from] ash::LoadingError),
    #[error("Vulkan said no: {0}")]
    Vulkan(#[from] vk::Result),
}

/// Every card the loader knows, in the loader's order.
///
/// The instance is made and thrown away here: cards are described without a device, so nothing is
/// turned on and no memory is taken from the ones the renderer will ask for later.
pub fn cards(entry: &ash::Entry) -> Result<Vec<Card>, Error> {
    let app = vk::ApplicationInfo::default()
        .application_name(c"tequila")
        .engine_name(c"tequila-vk")
        .api_version(vk::API_VERSION_1_1);
    let instance = unsafe {
        entry.create_instance(
            &vk::InstanceCreateInfo::default().application_info(&app),
            None,
        )?
    };
    let described = describe(&instance);
    unsafe { instance.destroy_instance(None) };
    described
}

fn describe(instance: &ash::Instance) -> Result<Vec<Card>, Error> {
    let devices = unsafe { instance.enumerate_physical_devices()? };
    let mut cards = Vec::with_capacity(devices.len());
    for device in devices {
        // The 1.2/1.3 answers live in chained structures; a card older than the structure leaves it at
        // zero, which reads correctly as "it cannot".
        let mut v12 = vk::PhysicalDeviceVulkan12Properties::default();
        let mut id = vk::PhysicalDeviceIDProperties::default();
        let mut properties = vk::PhysicalDeviceProperties2::default()
            .push_next(&mut v12)
            .push_next(&mut id);
        unsafe { instance.get_physical_device_properties2(device, &mut properties) };
        let props = properties.properties;

        let mut f11 = vk::PhysicalDeviceVulkan11Features::default();
        let mut f12 = vk::PhysicalDeviceVulkan12Features::default();
        let mut f13 = vk::PhysicalDeviceVulkan13Features::default();
        let mut half = vk::PhysicalDeviceShaderFloat16Int8Features::default();
        let mut features = vk::PhysicalDeviceFeatures2::default()
            .push_next(&mut f11)
            .push_next(&mut f12)
            .push_next(&mut f13)
            .push_next(&mut half);
        unsafe { instance.get_physical_device_features2(device, &mut features) };
        // ash's `features2` does not write the plain `VkPhysicalDeviceFeatures` head back out, so the
        // sparseness answers are asked for on their own.
        let plain = unsafe { instance.get_physical_device_features(device) };

        let extensions = unsafe { instance.enumerate_device_extension_properties(device)? };
        let has = |name: &str| {
            extensions.iter().any(|extension| {
                extension
                    .extension_name_as_c_str()
                    .is_ok_and(|found| found.to_bytes() == name.as_bytes())
            })
        };

        let memory = unsafe { instance.get_physical_device_memory_properties(device) };
        let mut in_place_bytes = 0;
        for kind in memory.memory_types_as_slice() {
            // The card's own memory the processor may write: memory type 4 on the 5060 Ti, 15.93 GiB.
            let wants = vk::MemoryPropertyFlags::DEVICE_LOCAL
                | vk::MemoryPropertyFlags::HOST_VISIBLE
                | vk::MemoryPropertyFlags::HOST_COHERENT;
            if kind.property_flags.contains(wants)
                && let Some(heap) = memory.memory_heaps_as_slice().get(kind.heap_index as usize)
            {
                in_place_bytes = in_place_bytes.max(heap.size);
            }
        }

        let limits = props.limits;
        let view_slots = [
            v12.max_per_stage_descriptor_update_after_bind_sampled_images,
            v12.max_per_stage_descriptor_update_after_bind_samplers,
            v12.max_per_stage_descriptor_update_after_bind_storage_buffers,
            v12.max_per_stage_descriptor_update_after_bind_storage_images,
            v12.max_per_stage_descriptor_update_after_bind_uniform_buffers,
        ]
        .into_iter()
        .min()
        .unwrap_or(0);

        let facts = Facts {
            api: props.api_version,
            push_constants: limits.max_push_constants_size,
            view_slots,
            descriptor_sets: limits.max_bound_descriptor_sets,
            sparse_address_space: limits.sparse_address_space_size,
            sparse_buffer: plain.sparse_residency_buffer == vk::TRUE,
            sparse_image: plain.sparse_residency_image2_d == vk::TRUE,
            sparse_aliased: plain.sparse_residency_aliased == vk::TRUE,
            mesh_shader: has("VK_EXT_mesh_shader") || has("VK_NV_mesh_shader"),
            task_shader: has("VK_EXT_mesh_shader"),
            ray_query: has("VK_KHR_ray_query"),
            acceleration_structure: has("VK_KHR_acceleration_structure"),
            ray_pipeline: has("VK_KHR_ray_tracing_pipeline"),
            deferred_host_operations: has("VK_KHR_deferred_host_operations"),
            sync2: has("VK_KHR_synchronization2"),
            descriptor_indexing: f12.descriptor_indexing == vk::TRUE,
            subgroups: has("VK_KHR_shader_subgroup_extended_types"),
            half: f11.storage_buffer16_bit_access == vk::TRUE && half.shader_float16 == vk::TRUE,
            buffer_device_address: f12.buffer_device_address == vk::TRUE,
            in_place_bytes,
        };

        cards.push(Card {
            name: props
                .device_name_as_c_str()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            api: props.api_version,
            driver: props.driver_version,
            vendor: props.vendor_id,
            device: props.device_id,
            uuid: id.device_uuid,
            kind: props.device_type,
            can: Can::of(&facts),
            facts,
        });
    }
    Ok(cards)
}

/// Which of `cards` to use: a name or part of one, or a position in the list.
///
/// Without a name, the card with the most `in_place` memory among those that lack nothing — the same
/// one a gamer would pick without being asked — else simply the first card there is.
pub fn choose<'a>(cards: &'a [Card], wanted: Option<&str>) -> Option<&'a Card> {
    if let Some(wanted) = wanted {
        if let Ok(index) = wanted.parse::<usize>() {
            return cards.get(index);
        }
        let wanted = wanted.to_lowercase();
        return cards
            .iter()
            .find(|card| card.name.to_lowercase().contains(&wanted));
    }
    cards
        .iter()
        .filter(|card| card.can.lacks().is_empty())
        .max_by_key(|card| card.facts.in_place_bytes)
        .or_else(|| cards.first())
}
