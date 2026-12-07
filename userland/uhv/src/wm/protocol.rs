#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub enum WmRequest {
	CreateWindow { x: i32, y: i32, w: i32, h: i32, title: [u8; 64]},
	DestroyWindow { id: u32 },
	FillRect { id:u32, x: i32, y: i32, w: i32, h: i32, color: u32},
	DrawText { id: u32, x: i32, y: i32, text: [u8; 128], color: u32, scale: u32 },
	DrawLine { id: u32, x0: i32, y0: i32, x1:i32, y1: i32, w: u32, color: u32,  },
	Present { id: u32 }
}
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub enum WmEvent {
	WindowCreated { id: u32 },
	MouseMove { x: i32, y: i32 },
	MouseButton { button: u8, pressed: bool, x: i32, y: i32 },
	Key { code: u32, pressed: bool },
	FocusGained { id: u32 },
	FocusLost { id: u32 },
	CloseRequested { id: u32 },
}
