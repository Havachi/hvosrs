#![no_std]
#![no_main]
extern crate alloc;
use uhv::{protocol::WmEvent, *};

#[unsafe(no_mangle)]
extern "Rust" fn main(_: isize, _: *const *const u8) -> i32 {
    println!("wmtest started");
    let Some(mut wm) = WmConnection::connect().ok() else { return -1; };

    let Ok(win_id) = wm.create_window(100, 100, 600, 500, b"wmtest") else { return -1; };
    println!("win_id: {}", win_id);

    let Ok(_) = wm.draw_text(win_id, 10, 10, b"text inside", 0x00ff0000, 1) else { return -1; };
    let Ok(_) = wm.present(win_id) else { return -1; };

    loop {
        match wm.poll_event() {
            Ok(Some(WmEvent::CloseRequested { .. })) => break,
            Ok(Some(WmEvent::Key { code, pressed: true })) => {
                if code == b'q' as u32 { break; }
                println!("kdb: {code}")
            }
            Ok(Some(_)) => {}
            Ok(None) => {}
            Err(_) => break,
        }
        nanosleep(0, 16_000_000);
    }


    let _ = wm.destroy_window(win_id);
    0
}
