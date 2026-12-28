//! Vulkan directly, with no D3D12 in between.
//!
//! The renderer in `tequila-pc` speaks D3D12 today and reaches Vulkan through vkd3d-proton. This crate
//! is the other end of `docs/vulkan-route-plan.md`: the card as Vulkan sees it, what it can, the DXIL to
//! SPIR-V translator, and later the memory, descriptors, pipelines and swapchain the plan walks through.
//!
//! Kept apart from `tequila-pc` on purpose. Nothing here names a Windows type, so it builds and its
//! tests run on Linux as well as on Windows; under Wine it reaches `vulkan-1.dll` through winevulkan
//! (`ash` loads the loader at run time, no import library).
//!
//! - [`can`] — what a card can, in the shape the renderer already asks for (`model`, `binding`, `tiles`,
//!   `mesh`, `rays`, `barriers`, `in_place`).
//! - [`card`] — which cards there are, and each one's name, versions and [`can::Facts`].
//! - [`dxil`] — DXIL to SPIR-V through dxil-spirv's C API (feature `dxil`).

pub mod can;
pub mod card;
#[cfg(feature = "dxil")]
pub mod dxil;

pub use can::{Can, Facts};
pub use card::{Card, Error, cards, choose};
