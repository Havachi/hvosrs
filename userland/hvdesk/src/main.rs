#![no_std]
#![no_main]
extern crate alloc;

use alloc::{string::String, vec::{self, Vec}};
use uhv::{
    graphics::{Color, DEFAULT_OSPALETTE, Rect, image::load_image}, protocol::WmEvent, screen::Screen, time::fmt_hms_buf, *,
};

// ---- Constants -------------------------------------------------------------

const TASKBAR_BASE_COLOR: u32 = DEFAULT_OSPALETTE.panel.as_u32_with_alpha();
const TASKBAR_TEXT_COLOR: u32 = 0xFFFF_FFFF;
const TASKBAR_HEIGHT: i32 = 36;
const CLOCK_PREF_W: i32 = 8 * CHAR_W + 16;
const GAP: i32 = 4;

const CHAR_W: i32 = 8;
const CHAR_HALF: i32 = CHAR_W / 2;

const MENU_W: i32 = 160;
const MENU_ROW: i32 = 24;
const MENU_MIN_H: i32 = MENU_ROW * 4;
const MENU_TOP_PAD: i32 = 4;

const DT_REG: u8 = 8;
const TASK_PREF_W: i32 = 120;
const TASK_MIN_W: i32 = 48;

// ---- Entry point -----------------------------------------------------------

#[unsafe(no_mangle)]
extern "Rust" fn main(_: isize, _: *const *const u8) -> i32 {
    println!("desk running");

    let Ok(mut wm) = WmConnection::connect() else { return -1; };
    let Ok(screen) = WmConnection::get_screen(0) else { return -1; };

    let Ok(desktop_id) = create_background(&mut wm, screen) else { return -1; };
    let Ok(mut bar) = Taskbar::empty(&mut wm, screen) else {
        let _ = wm.destroy_window(desktop_id);
        return -1;
    };
    let _ = wm.subscribe_desktop();
    bar.add_item(TaskbarItem::start());
    bar.add_item(TaskbarItem::spacer());
    bar.add_item(TaskbarItem::clock());

    if bar.draw(&mut wm).is_err() || bar.redraw_clock(&mut wm).is_err() {
        destroy_desk(&mut wm, desktop_id, &bar);
        return -1;
    }

    let _ = wm.present(desktop_id);
    let _ = wm.present(bar.id);

    loop {
        let _ = bar.redraw_clock(&mut wm);

        loop {
            match wm.poll_event() {
                Ok(Some(WmEvent::CloseRequested { .. })) => {
                    destroy_desk(&mut wm, desktop_id, &bar);
                    return 0;
                }
                Ok(Some(WmEvent::MouseButton { id, button, pressed, x, y })) => {
                    if !pressed || button != 0 {
                        break;
                    }
                    if !bar.on_click_menu(&mut wm, id, y) {
                        bar.on_click(&mut wm, id, x, y);
                    }
                }
                Ok(Some(WmEvent::WindowMapped { id, title })) => {
                    let n = title.iter().position(|&b| b == 0).unwrap_or(title.len());
                    bar.add_task(id, title[..n].to_vec());
                    let _ = bar.draw(&mut wm);
                    let _ = wm.present(bar.id);
                }
                Ok(Some(WmEvent::WindowUnmapped { id })) => {
                    bar.remove_task(id);
                    let _ = bar.draw(&mut wm);
                    let _ = wm.present(bar.id);
                }
                Ok(Some(WmEvent::WindowActivated { id })) => {
                    bar.set_focused_task(id);
                    let _ = bar.draw(&mut wm);
                    let _ = wm.present(bar.id);
                }
                Ok(Some(_)) => {},
                Ok(_) => break,
                Err(_) => {
                    destroy_desk(&mut wm, desktop_id, &bar);
                    return -1;
                }
            }
        }
        nanosleep(0, 4_000_000);
    }
}

fn destroy_desk(wm: &mut WmConnection, desktop_id: WindowId, bar: &Taskbar) {
    for slot in &bar.slots {
        if let BarItemKind::Start { menu: Some(id), .. } = slot.kind {
            let _ = wm.destroy_window(id);
        }
    }
    let _ = wm.destroy_window(bar.id);
    let _ = wm.destroy_window(desktop_id);
}

fn create_background(wm: &mut WmConnection, screen: Screen) -> Result<WindowId, i64> {
    let w = screen.width as i32;
    let h = screen.height as i32;
    let id = wm.create_desktop(0, 0, w, h)?;
    wm.fill_rect(id, 0, 0, w, h, Color::black().with_alpha(0xff))?;
    draw_file(wm, id, "/usr/share/wallpaper/wp.bmp\0", 0, 0)?;
    Ok(id)
}

fn draw_file(wm: &mut WmConnection, win: WindowId, path: &str, x: i32, y: i32) -> Result<(), i64> {
    let image = load_image(path).map_err(|err| match err {
        uhv::graphics::image::ImageError::Io(n) => n,
        _ => -1,
    })?;
    wm.draw_image(win, x, y, &image)
}

// ---- Taskbar ---------------------------------------------------------------

type ClickFn = fn(&mut WmConnection, &mut TaskbarItem);

pub struct TaskbarItem {
    kind: BarItemKind,
    /// Screen-space rect (absolute coords). `relayout` sets this to
    /// `(x, bar.y)` so popups and hit-testing can use it directly.
    rect: Rect,
    on_click: Option<ClickFn>,
    pref_w: i32,
    min_w: i32,
    flex: i32,
}

impl TaskbarItem {
    pub fn start() -> Self {
        Self {
            kind: BarItemKind::Start { pressed: false, menu: None, entries: scan_app() },
            rect: Rect::new(0, 0, 0, 0),
            on_click: Some(toggle_start_menu),
            pref_w: 5 * CHAR_W + 8,
            min_w: 5 * CHAR_W,
            flex: 0,
        }
    }

    pub fn spacer() -> Self {
        Self {
            kind: BarItemKind::Spacer,
            rect: Rect::new(0, 0, 0, 0),
            on_click: None,
            pref_w: 0,
            min_w: 0,
            flex: 1,
        }
    }

    pub fn clock() -> Self {
        Self {
            kind: BarItemKind::Clock,
            rect: Rect::new(0, 0, 0, 0),
            on_click: None,
            pref_w: CLOCK_PREF_W,
            min_w: 8 * CHAR_W,
            flex: 0,
        }
    }

    pub fn task(id: WindowId, title: Vec<u8>) -> Self {
        Self {
            kind: BarItemKind::Task { id, title, focused: true },
            rect: Rect::new(0, 0, 0, 0),
            on_click: Some(activate_task),
            pref_w: TASK_PREF_W,
            min_w: TASK_MIN_W,
            flex: 0,
        }
    }
}

pub enum BarItemKind {
    Start { pressed: bool, menu: Option<WindowId>, entries: Vec<MenuEntry> },
    Spacer,
    Clock,
    Task { id: WindowId, title: Vec<u8>, focused: bool },
}

pub struct Taskbar {
    id: WindowId,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    /// Slot rects are stored in **screen coordinates**.
    slots: Vec<TaskbarItem>,
}

impl Taskbar {
    pub fn empty(wm: &mut WmConnection, screen: Screen) -> Result<Taskbar, i64> {
        let sw = screen.width as i32;
        let sh = screen.height as i32;
        let y = sh - TASKBAR_HEIGHT;
        let id = wm.create_panel(0, y, sw, TASKBAR_HEIGHT)?;
        wm.fill_rect(id, 0, 0, sw, TASKBAR_HEIGHT, TASKBAR_BASE_COLOR)?;
        Ok(Taskbar { id, x: 0, y, w: sw, h: TASKBAR_HEIGHT, slots: Vec::new() })
    }

    pub fn add_item(&mut self, item: TaskbarItem) {
        self.slots.push(item);
        self.relayout();
    }

    pub fn remove_item(&mut self, index: usize) -> TaskbarItem {
        let item = self.slots.remove(index);
        self.relayout();
        item
    }

    /// Slot rects are placed at `(x, self.y)` — screen coordinates.
    pub fn relayout(&mut self) {
        let n = self.slots.len();
        if n == 0 {
            return;
        }

        let gaps = (n as i32 - 1) * GAP;
        let mut fixed = gaps;
        let mut flex_sum = 0;
        for item in &self.slots {
            if item.flex == 0 {
                fixed += item.pref_w;
            } else {
                flex_sum += item.flex;
            }
        }

        let free = self.w - fixed;
        let mut widths = Vec::with_capacity(n);

        if free >= 0 {
            let mut remaining = free;
            let mut flex_left = flex_sum;
            for item in &self.slots {
                if item.flex == 0 || flex_left == 0 {
                    widths.push(item.pref_w);
                } else {
                    let w = remaining * item.flex / flex_left;
                    remaining -= w;
                    flex_left -= item.flex;
                    widths.push(w);
                }
            }
        } else {
            // Over budget: flex items drop to min_w, fixed items absorb the rest.
            let mut task_count = 0;
            let mut reserved = gaps;
            for item in &self.slots {
                match item.kind {
                    BarItemKind::Task { .. } => task_count += 1,
                    BarItemKind::Spacer => reserved += item.min_w,
                    _ => reserved += item.pref_w, 
                }
            }
            let task_w = if task_count == 0 {
                0
            } else {
                ((self.w - reserved) / task_count).clamp(TASK_MIN_W, TASK_PREF_W)
            };

            for item in &self.slots {
                match item.kind {
                    BarItemKind::Task { .. } => widths.push(task_w),
                    BarItemKind::Spacer => widths.push(item.min_w),
                    _ => widths.push(item.pref_w),
                }
            }
        }

        let mut x = self.x;
        for (item, w) in self.slots.iter_mut().zip(widths) {
            item.rect.set_pos(x, self.y);
            item.rect.set_size(w, self.h);
            x += w + GAP;
        }
    }

    pub fn draw(&mut self, wm: &mut WmConnection) -> Result<(), i64> {
        wm.fill_rect(self.id, 0, 0, self.w, self.h, TASKBAR_BASE_COLOR)?;
        let base = Color::from_u32(TASKBAR_BASE_COLOR);

        for slot in &self.slots {
            let sx = slot.rect.x();
            let sy = slot.rect.y();
            let w = slot.rect.w();
            let h = slot.rect.h();
            // Draw APIs take window-local coords; slot rects are screen-space.
            let lx = sx - self.x;
            let ly = sy - self.y;

            match &slot.kind {
                BarItemKind::Start { pressed, .. } => {
                    let bx = lx + 3;
                    let by = ly + 3;
                    let bw = w - 4;
                    let bh = h - 6;
                    let color = if *pressed {
                        DEFAULT_OSPALETTE.border_focused.as_u32_with_alpha()
                    } else {
                        DEFAULT_OSPALETTE.menu_row.as_u32_with_alpha()
                    };
                    wm.fill_rect(self.id, bx, by, bw, bh, color)?;
                    draw_centered_text(wm, self.id, lx, ly, w, h, b"Start")?;
                }
                BarItemKind::Spacer => {}
                BarItemKind::Clock => {
                    draw_clock_face(wm, self.id, lx, ly, w, h, base)?;
                    let mut dt = SysTime {millis:0};
                    let _ = sys_clock_gettime(0, &mut dt);
                    let mut timebuf = [0u8;32];
                    let text = fmt_hms_buf(dt.millis, &mut timebuf);
                    draw_centered_text(wm, self.id, lx, ly, w, h, text)?;
                }
                BarItemKind::Task { title, focused, .. } => {
                    let bx = lx + 3;
                    let by = ly + 3;
                    let bw = w - 4;
                    let bh = h - 6;
                    wm.fill_rect(
                        self.id, bx, by, bw, bh,
                        DEFAULT_OSPALETTE.title_focused.as_u32_with_alpha()
                    )?;
                    if *focused {
                        wm.fill_rect(
                            self.id, bx, by + bh - 2, bw, 2,
                            DEFAULT_OSPALETTE.accent.as_u32_with_alpha()
                        )?;   
                    }
                    let max_chars = (((bw - 8) / CHAR_W).max(0)) as usize;
                    let label = ellipsize_title(title, max_chars);
                    draw_centered_text(wm, self.id, lx, ly, w, h, &label)?;
                }
            }
        }
        Ok(())
    }

    /// Re-render just the clock slot (background + time) and present.
    pub fn redraw_clock(&mut self, wm: &mut WmConnection) -> Result<(), i64> {
        let Some(slot) = self.slots.iter().find(|s| matches!(s.kind, BarItemKind::Clock)) else {
            return Ok(());
        };
        let lx = slot.rect.x() - self.x;
        let ly = slot.rect.y() - self.y;
        let w = slot.rect.w();
        let h = slot.rect.h();
        let base = Color::from_u32(DEFAULT_OSPALETTE.panel.as_u32_with_alpha());

        draw_clock_face(wm, self.id, lx, ly, w, h, base)?;

        let mut dt = SysTime { millis: 0 };
        let _ = sys_clock_gettime(0, &mut dt);
        let mut timebuf = [0u8; 32];
        let text = fmt_hms_buf(dt.millis, &mut timebuf);

        draw_centered_text(wm, self.id, lx, ly, w, h, text)?;

        wm.present(self.id)?;
        Ok(())
    }

    pub fn on_click(&mut self, wm: &mut WmConnection, id: WindowId, x: i32, y: i32) {
        if id != self.id {
            return;
        }
        // Event coords are window-local; slot rects are screen-space.
        let x = self.x + x;
        let y = self.y + y;
        let Some(slot) = self.slots.iter_mut().find(|s| s.rect.contains(x, y)) else {
            return;
        };
        if let Some(f) = slot.on_click {
            f(wm, slot);
        }
        let _ = self.draw(wm);
        let _ = wm.present(self.id);
    }
    /// Returns `true` if the click landed on the currently-open start menu.
    pub fn on_click_menu(&mut self, wm: &mut WmConnection, id: WindowId, y: i32) -> bool {
        let Some(slot) = self.slots.iter_mut().find(|slot| {
            matches!(slot.kind, BarItemKind::Start { menu: Some(menu_id), .. } if menu_id == id)
        }) else {
            return false;
        };

        let row = (y - MENU_TOP_PAD) / MENU_ROW;
        if let BarItemKind::Start { entries, .. } = &mut slot.kind {
            if row >= 0 {
                if let Some(entry) = entries.get(row as usize) {
                    launch(entry.path.clone(), entry.terminal);
                }
            }
        }

        if let BarItemKind::Start { pressed, menu, .. } = &mut slot.kind {
            if let Some(menu_id) = menu.take() {
                let _ = wm.destroy_window(menu_id);
            }
            *pressed = false;
        }

        let _ = self.draw(wm);
        let _ = wm.present(self.id);
        true
    }

    pub fn spacer_index(&self) -> usize {
        for (i, item) in self.slots.iter().enumerate() {
            if let BarItemKind::Spacer = item.kind {
                return i;
            }
        }
        0
    }

    pub fn add_task(&mut self, id: u32, title: Vec<u8>) {
        self.slots.insert(self.spacer_index(), TaskbarItem::task(id, title));
        self.relayout();
    }

    pub fn remove_task(&mut self, sid: u32) {
        let idx = self.slots.iter().position(|s| {
            if let BarItemKind::Task { id, .. } = s.kind {
                id == sid
            } else {
                false
            }
        });
        if let Some(idx) = idx {
            self.slots.remove(idx);
            self.relayout();
        }
    }

    pub fn set_focused_task(&mut self, sid: u32) {
        for s in self.slots.iter_mut() {
            if let BarItemKind::Task { id, title, .. } = &s.kind {
                s.kind = BarItemKind::Task {
                    id: *id,
                    title: title.clone(),
                    focused: *id == sid
                };
            }
        }
    }

}

fn draw_clock_face(
    wm: &mut WmConnection,
    win: WindowId,
    lx: i32,
    ly: i32,
    w: i32,
    h: i32,
    base: Color,
) -> Result<(), i64> {
    let _ = wm.fill_rect(win, lx, ly, w, h, base.as_u32_with_alpha());
    Ok(())
}

fn draw_centered_text(
    wm: &mut WmConnection,
    win: WindowId,
    lx: i32,
    ly: i32,
    w: i32,
    h: i32,
    text: &[u8],
) -> Result<(), i64> {
    let tx = lx + w / 2 - text.len() as i32 * CHAR_HALF;
    let ty = ly + h / 2 - CHAR_HALF;
    wm.draw_text(win, tx, ty, text, TASKBAR_TEXT_COLOR, 1)
}

fn ellipsize_title(title: &[u8], max_chars: usize) -> Vec<u8> {
    if title.len() <= max_chars {
        return title.to_vec();
    }
    if max_chars <= 3 {
        return alloc::vec![b'.'; max_chars];
    }
    let mut out = title[..max_chars - 3].to_vec();
    out.extend_from_slice(b"...");
    out
}

pub fn toggle_start_menu(wm: &mut WmConnection, item: &mut TaskbarItem) {
    let BarItemKind::Start { pressed, menu, entries } = &mut item.kind else { return; };

    if let Some(id) = menu.take() {
        let _ = wm.destroy_window(id);
        *pressed = false;
        return;
    }

    *entries = scan_app();
    let menu_h = (8 + entries.len() as i32 * MENU_ROW).max(MENU_MIN_H);

    // `item.rect` is screen-space, so the popup's bottom edge is
    // `item.rect.y()` and it extends upward by `menu_h`. This is the
    // original working behavior.
    let Ok(id) = wm.create_popup(item.rect.x(), item.rect.y() - menu_h, MENU_W, menu_h) else {
        return;
    };

    let base = Color::from_u32(DEFAULT_OSPALETTE.menu.as_u32_with_alpha());
    let _ = wm.fill_rect(id, 0, 0, MENU_W, menu_h, base.with_alpha(0xDF));
    for (i, entry) in entries.iter().enumerate() {
        let y = i as i32 * MENU_ROW + MENU_TOP_PAD;
        let _ = wm.fill_rect(id, 4, y, MENU_W - 8, MENU_ROW - 4, DEFAULT_OSPALETTE.menu_row.as_u32_with_alpha());
        let _ = wm.draw_text(id, 12, y + CHAR_HALF, &entry.label, 0xFFFFFFFF, 1);
    }
    let _ = wm.present(id);

    *menu = Some(id);
    *pressed = true;
}

pub fn activate_task(wm: &mut WmConnection, item: &mut TaskbarItem) {
    let BarItemKind::Task { id, .. } = item.kind else { return; };
    let _ = wm.activate_window(id);
}

// ---- App launcher ----------------------------------------------------------

pub struct MenuEntry {
    label: Vec<u8>,
    path: Vec<u8>,
    terminal: bool,
}

fn launch(path: Vec<u8>, term: bool) {
    if term {
        let pid = fork();
        if pid == 0 {
            execve(b"/bin/hvterm", [b"/bin/hvterm".as_ptr(), path.as_ptr(), core::ptr::null()].as_ptr(), core::ptr::null());
            return;
        }
        return;
    }

    let pid = fork();
    if pid == 0 {
        let argv: [*const u8; 2] = [path.as_ptr(), core::ptr::null()];
        execve(&path, argv.as_ptr(), core::ptr::null());
        exit(1);
    }
}

fn scan_app() -> Vec<MenuEntry> {
    const APPS: &str = "/usr/share/applications";

    let fd = open(
        APPS.as_bytes(),
        (VfsFileOpenflags::O_DIRECTORY | VfsFileOpenflags::O_RDONLY).bits() as u64,
    );
    if fd < 0 {
        return Vec::new();
    }

    let mut names = Vec::new();
    let mut raw = [0u8; 512];
    loop {
        let n = getdents(fd, &mut raw);
        if n <= 0 {
            break;
        }
        // struct linux_dirent64: ino(8) off(8) reclen(2) type(1) name(...)
        let mut off = 0usize;
        while off + 19 <= n as usize {
            let reclen = u16::from_le_bytes([raw[off + 16], raw[off + 17]]) as usize;
            if reclen == 0 || off + reclen > n as usize {
                break;
            }
            let name_bytes = &raw[off + 19..off + reclen];
            let name_end = name_bytes.iter().position(|&b| b == 0).unwrap_or(0);
            let name = &name_bytes[..name_end];
            if raw[off + 18] == DT_REG && name.ends_with(b".desktop") {
                names.push(name.to_vec());
            }
            off += reclen;
        }
    }
    close(fd);

    let mut entries = Vec::new();
    for name in names {
        let mut path = String::from(APPS);
        path.push('/');
        path.push_str(core::str::from_utf8(&name).unwrap_or(""));
        let Ok(text) = read_file(&path) else { continue };
        if let Some(entry) = parse_desktop(&text) {
            entries.push(entry);
        }
    }
    entries.sort_by(|a, b| a.label.cmp(&b.label));
    entries
}

/// Parse only the `[Desktop Entry]` section. Later sections are ignored.
fn parse_desktop(buf: &[u8]) -> Option<MenuEntry> {
    let mut label = None;
    let mut path = None;
    let mut terminal = false;
    let mut in_entry = false;

    for line in buf.split(|&b| b == b'\n') {
        let line = line.strip_suffix(&[b'\r']).unwrap_or(line);

        if line.first() == Some(&b'[') {
            in_entry = line == b"[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }

        let Some(eq) = line.iter().position(|&b| b == b'=') else { continue; };
        let key = &line[..eq];
        let value = &line[eq + 1..];

        if key == b"Name" && label.is_none() {
            label = Some(value.to_vec());
        } else if key == b"Exec" && path.is_none() {
            let mut path_bytes = value.to_vec();
            path_bytes.push(0);
            path = Some(path_bytes);
        } else if key == b"Terminal" {
            terminal = value == b"true";
        }
    }

    Some(MenuEntry { label: label?, path: path?, terminal })
}