//! What a card can, in the shape the renderer already asks for.
//!
//! `apps/larp/src/native/card.rs` asks a D3D12 device a handful of questions and keeps the answers in
//! `Can`: shader model, resource binding tier, tiled resources, mesh shaders, raytracing, enhanced
//! barriers, and whether there is memory the processor writes in place. A Vulkan card answers the same
//! questions through its limits, features and extensions — `docs/vulkan-route-plan.md` §3 has the table —
//! so the gate keeps its shape and the renderer's checks (`traces()`, `lacks()`) stay as they are.
//!
//! [`Facts`] is plain data: [`card`](crate::card) fills it from a real card, and the tests fill it by
//! hand. Nothing in this module calls Vulkan.

/// Room for a million views at once, which the renderer's tables are built for.
pub const VIEWS: u32 = 1_000_000;
/// D3D12's root constants are at most 64 words; Vulkan's push constants must cover the same.
pub const PUSH_CONSTANTS: u32 = 256;
/// The four descriptor sets the binding plan needs (views, samplers, raw, system).
pub const DESCRIPTOR_SETS: u32 = 4;
/// A tiled window is 4 GiB; the address space has to hold several.
pub const SPARSE_SPAN: u64 = 4 << 30;
/// Below this, `in_place` is not worth saying yes to: the engine writes its rings here.
pub const IN_PLACE_BYTES: u64 = 256 << 20;

/// The answers a card gives about itself, already reduced to what the gate reads.
///
/// The names follow the Vulkan values they come from: `view_slots` is the smallest of the five
/// `maxPerStageDescriptorUpdateAfterBind*` limits, `sparse_address_space` is
/// `sparseAddressSpaceSize`, `in_place_bytes` is the biggest `DEVICE_LOCAL | HOST_VISIBLE` heap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// `apiVersion`, packed as `vk::make_api_version` packs it.
    pub api: u32,
    /// `maxPushConstantsSize`, and what the plan needs: 256 bytes for D3D12's 64 root words.
    pub push_constants: u32,
    /// The room for views: one million of each kind in one stage, updated after binding.
    pub view_slots: u32,
    /// `maxBoundDescriptorSets`.
    pub descriptor_sets: u32,
    /// `sparseAddressSpaceSize`, which also caps one sparse buffer.
    pub sparse_address_space: u64,
    pub sparse_buffer: bool,
    pub sparse_image: bool,
    pub sparse_aliased: bool,
    /// `VK_EXT_mesh_shader` (or `VK_NV_mesh_shader`), and task shaders on top of it.
    pub mesh_shader: bool,
    pub task_shader: bool,
    /// `VK_KHR_ray_query` and an acceleration structure that can be built.
    pub ray_query: bool,
    pub acceleration_structure: bool,
    pub ray_pipeline: bool,
    pub deferred_host_operations: bool,
    pub sync2: bool,
    pub descriptor_indexing: bool,
    /// Subgroups and wave operations, which shader model 6.6 programs use freely.
    pub subgroups: bool,
    /// 16-bit storage and arithmetic: the pack carries halves, and the card kind is `…+half`.
    pub half: bool,
    pub buffer_device_address: bool,
    /// The biggest `DEVICE_LOCAL | HOST_VISIBLE | HOST_COHERENT` heap, in bytes (the card's BAR).
    pub in_place_bytes: u64,
}

/// What this renderer cannot do without, as far as a card says it can.
///
/// The same seven fields and the same thresholds as `native`'s `Can` in `apps/larp/src/native/card.rs`,
/// so log lines from either route read alike.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Can {
    /// Shader models, 0x66 and so on; the tiers of the rest.
    pub model: i32,
    pub binding: i32,
    pub tiles: i32,
    pub mesh: i32,
    pub rays: i32,
    pub barriers: bool,
    pub in_place: bool,
}

impl Can {
    pub const SHADER_MODEL_6_6: i32 = 0x66;
    /// D3D12's `D3D12_RAYTRACING_TIER_1_1`, which `traces()` compares against: ray query in any stage
    /// plus the structures it queries. Vulkan has no tiers, so the two we can name are 1.0 and 1.1.
    pub const RAYS_1_0: i32 = 10;
    pub const RAYS_1_1: i32 = 11;

    /// Reads a card's answers into the shape the renderer asks for.
    pub fn of(facts: &Facts) -> Can {
        // Programs of shader model 6.6 are translated before Vulkan sees them, so what is left to ask is
        // whether the cards can run what the translator emits: 16-bit values in storage, addresses the
        // programs compute themselves (buffer device address), and wave operations.
        let model = if facts.api >= ash::vk::API_VERSION_1_1
            && facts.half
            && facts.buffer_device_address
            && facts.subgroups
        {
            Can::SHADER_MODEL_6_6
        } else {
            0
        };

        // D3D12's resource binding tier 3 is "a million of everything in a table, descriptors written
        // after the shader is bound". Vulkan's `VK_EXT_descriptor_indexing` with the update-after-bind
        // limits at a million is the same promise; tier 1 (the renderer's fallback tables) is 128k.
        let binding = if facts.descriptor_indexing
            && facts.view_slots >= VIEWS
            && facts.descriptor_sets >= DESCRIPTOR_SETS
            && facts.push_constants >= PUSH_CONSTANTS
        {
            3
        } else if facts.view_slots >= 131_072 {
            1
        } else {
            0
        };

        // Tier 2 is buffers and 2D images filled piece by piece, with aliasing: `Space` reserves 4 GiB
        // windows and binds 64 KiB granules into them.
        let tiles = if facts.sparse_buffer
            && facts.sparse_image
            && facts.sparse_aliased
            && facts.sparse_address_space >= SPARSE_SPAN
        {
            2
        } else if facts.sparse_buffer {
            1
        } else {
            0
        };

        // D3D12's mesh tier 2 adds task shaders; the renderer asks for mesh alone (no amplification).
        let mesh = if facts.mesh_shader && facts.task_shader {
            2
        } else if facts.mesh_shader {
            1
        } else {
            0
        };

        // Ray query only: no state objects, no `DispatchRays`. The 1.1 tier is what the renderer reads
        // to know tracing is there at all; the pipeline pieces are what vkd3d-proton needed for it.
        let rays = if facts.ray_query
            && facts.acceleration_structure
            && facts.ray_pipeline
            && facts.deferred_host_operations
        {
            Can::RAYS_1_1
        } else if facts.ray_query && facts.acceleration_structure {
            Can::RAYS_1_0
        } else {
            0
        };

        Can {
            model,
            binding,
            tiles,
            mesh,
            rays,
            barriers: facts.sync2,
            in_place: facts.in_place_bytes >= IN_PLACE_BYTES,
        }
    }

    /// Whether the card can answer ray queries, which the renderer's `rays.rs` needs.
    pub fn traces(&self) -> bool {
        self.rays >= Can::RAYS_1_1
    }

    /// What is missing, in the words the D3D12 gate uses. Empty means the renderer can start.
    pub fn lacks(&self) -> Vec<&'static str> {
        [
            (
                self.model >= Can::SHADER_MODEL_6_6,
                "programs of shader model 6.6",
            ),
            (
                self.binding >= 3,
                "room for a million views at once (resource binding tier 3)",
            ),
            (
                self.tiles >= 2,
                "memory filled in piece by piece (tiled resources tier 2)",
            ),
            (self.mesh >= 1, "mesh shaders"),
            (self.barriers, "enhanced barriers"),
            (
                self.in_place,
                "memory the processor writes in place (GPU upload heaps)",
            ),
        ]
        .into_iter()
        .filter(|(can, _)| !can)
        .map(|(_, what)| what)
        .collect()
    }
}

/// The same line the D3D12 gate prints into the run log, so the two routes read alike.
///
/// The tiers are this gate's own scale for Vulkan (`cards` in §3 of the plan), not D3D12's enum
/// values; only the shader model is the same number (0x66, which D3D12 prints as `66` and decimal
/// `Debug` would print as 102).
impl std::fmt::Display for Can {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Can {{ model: {:x}, binding: {}, tiles: {}, mesh: {:x}, rays: {:x}, barriers: {}, in_place: {} }}",
            self.model,
            self.binding,
            self.tiles,
            self.mesh,
            self.rays,
            self.barriers,
            self.in_place
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An RTX 5060 Ti as `vulkaninfo` described it on this PC (docs/vulkan-route-plan.md §3).
    fn blackwell() -> Facts {
        Facts {
            // `ash`'s headers stop at 1.3, but the number a card reports is its own: 1.4.368 here.
            api: ash::vk::make_api_version(0, 1, 4, 368),
            push_constants: 256,
            view_slots: 1_048_576,
            descriptor_sets: 32,
            sparse_address_space: 1 << 40,
            sparse_buffer: true,
            sparse_image: true,
            sparse_aliased: true,
            mesh_shader: true,
            task_shader: true,
            ray_query: true,
            acceleration_structure: true,
            ray_pipeline: true,
            deferred_host_operations: true,
            sync2: true,
            descriptor_indexing: true,
            subgroups: true,
            half: true,
            buffer_device_address: true,
            in_place_bytes: 15_930_000_000,
        }
    }

    #[test]
    fn a_blackwell_card_wants_nothing() {
        let can = Can::of(&blackwell());
        assert_eq!(can.lacks(), Vec::<&'static str>::new());
        assert!(can.traces());
        assert_eq!(can.model, Can::SHADER_MODEL_6_6);
        assert_eq!((can.binding, can.tiles, can.mesh), (3, 2, 2));
        assert_eq!(can.rays, Can::RAYS_1_1);
    }

    #[test]
    fn an_empty_card_lacks_all_of_it() {
        let can = Can::of(&Facts::default());
        assert_eq!(
            can.lacks(),
            vec![
                "programs of shader model 6.6",
                "room for a million views at once (resource binding tier 3)",
                "memory filled in piece by piece (tiled resources tier 2)",
                "mesh shaders",
                "enhanced barriers",
                "memory the processor writes in place (GPU upload heaps)",
            ]
        );
        assert!(!can.traces());
    }

    #[test]
    fn one_missing_thing_is_named_alone() {
        let cases: [(fn(&mut Facts), &str); 6] = [
            (|f| f.half = false, "programs of shader model 6.6"),
            (
                |f| f.view_slots = VIEWS - 1,
                "room for a million views at once (resource binding tier 3)",
            ),
            (
                |f| f.sparse_aliased = false,
                "memory filled in piece by piece (tiled resources tier 2)",
            ),
            (|f| f.mesh_shader = false, "mesh shaders"),
            (|f| f.sync2 = false, "enhanced barriers"),
            (
                |f| f.in_place_bytes = IN_PLACE_BYTES - 1,
                "memory the processor writes in place (GPU upload heaps)",
            ),
        ];
        for (break_it, named) in cases {
            let mut facts = blackwell();
            break_it(&mut facts);
            assert_eq!(Can::of(&facts).lacks(), vec![named], "{named}");
        }
    }

    #[test]
    fn a_smaller_table_is_tier_one_not_three() {
        let mut facts = blackwell();
        facts.view_slots = 131_072;
        facts.descriptor_indexing = false;
        let can = Can::of(&facts);
        assert_eq!(can.binding, 1);
        assert_eq!(
            can.lacks(),
            vec!["room for a million views at once (resource binding tier 3)"]
        );
    }

    #[test]
    fn mesh_without_task_shaders_is_tier_one() {
        let mut facts = blackwell();
        facts.task_shader = false;
        assert_eq!(Can::of(&facts).mesh, 1);
        assert!(Can::of(&facts).lacks().is_empty());
    }

    #[test]
    fn ray_query_alone_is_tier_one_point_oh() {
        let mut facts = blackwell();
        facts.ray_pipeline = false;
        let can = Can::of(&facts);
        assert_eq!(can.rays, Can::RAYS_1_0);
        // Tracing is there, but `traces()` asks for the 1.1 tier the renderer wants.
        assert!(!can.traces());
        assert!(can.lacks().is_empty());
    }

    #[test]
    fn no_acceleration_structure_is_no_tracing() {
        let mut facts = blackwell();
        facts.acceleration_structure = false;
        assert_eq!(Can::of(&facts).rays, 0);
    }

    #[test]
    fn sparse_buffers_alone_are_tier_one() {
        let mut facts = blackwell();
        facts.sparse_image = false;
        assert_eq!(Can::of(&facts).tiles, 1);
    }

    #[test]
    fn in_place_wants_a_quarter_of_a_gibibyte() {
        let mut facts = blackwell();
        facts.in_place_bytes = IN_PLACE_BYTES;
        assert!(Can::of(&facts).in_place);
        facts.in_place_bytes = IN_PLACE_BYTES - 1;
        assert!(!Can::of(&facts).in_place);
    }
}
