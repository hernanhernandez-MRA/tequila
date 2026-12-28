//! Prints the cards Vulkan finds and what each says it can, in the shape the renderer asks for.
//!
//!     cargo run -p tequila-vk --bin vk-card
//!     cargo run -p tequila-vk --bin vk-card -- "5060"
//!
//! Exit code 1 when the card chosen lacks something the renderer needs, which is what a launcher check
//! reads. `TEQUILA_VK_DEVICE` does the same job as the argument, as `VKD3D_FILTER_DEVICE_NAME` did.

use std::process::ExitCode;

fn main() -> ExitCode {
    let wanted = std::env::args()
        .nth(1)
        .or_else(|| std::env::var("TEQUILA_VK_DEVICE").ok());
    let entry = match unsafe { ash::Entry::load() } {
        Ok(entry) => entry,
        Err(err) => {
            eprintln!("no Vulkan loader: {err}");
            return ExitCode::FAILURE;
        }
    };
    let cards = match tequila_vk::cards(&entry) {
        Ok(cards) => cards,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    if cards.is_empty() {
        eprintln!("no Vulkan cards");
        return ExitCode::FAILURE;
    }
    for (index, card) in cards.iter().enumerate() {
        println!(
            "card {index}: {} ({:04x}:{:04x}), Vulkan {}, driver {:#x}, {:?}, {} MiB in place",
            card.name,
            card.vendor,
            card.device,
            card.api_text(),
            card.driver,
            card.kind,
            card.facts.in_place_bytes / (1 << 20),
        );
        println!("  {}", card.can);
        let lacks = card.can.lacks();
        if lacks.is_empty() {
            println!("  lacks nothing");
        } else {
            println!("  lacks {}", lacks.join(", "));
        }
    }
    let chosen = match tequila_vk::choose(&cards, wanted.as_deref()) {
        Some(card) => card,
        None => {
            eprintln!("no card matches {wanted:?}");
            return ExitCode::FAILURE;
        }
    };
    println!("chosen: {}", chosen.name);
    if chosen.can.lacks().is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
