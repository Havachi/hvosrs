use crate::{drivers::display::fbdev::{self, FBDEV}, kwarn, limine_requests::{FRAMEBUFFER, RSDP}};

pub mod serial;
pub mod display;
pub mod apic;
pub mod acpi;
pub mod keyboard;
pub mod block;
pub mod pci;
pub mod io;
pub mod ps2;


pub fn init() {

	if let Some(fb_res) = FRAMEBUFFER.response() {
        if let Some(fb) = fb_res.framebuffers().first() {
            display::fbdev_init(fb);
            {
                let fbdev = FBDEV.lock();
                display::console_init(&fbdev);
            }
        }
    } else {
        kwarn!("No framebuffer found")
    }

    if let Some(rsdp_res) = RSDP.response() {
        let addr = rsdp_res.address as *const u8;
        acpi::init(addr);
    } else {
        kwarn!("No rsdp available");
    }

	keyboard::init();
    pci::init();
    block::init();
}