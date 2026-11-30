pub mod fbdev;
mod display;
mod console;

pub use display::KernelDisplay;
pub use console::{KernelConsole, init as console_init, write_bytes, _console_print, _console_eprint};
pub use fbdev::{FbDevice, FbInfo, FBDEV, init as fbdev_init};