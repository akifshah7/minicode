//! The real window, keyboard, mouse and clipboard, through SDL2. This is the
//! only file that talks to SDL; the handful of functions, constants and
//! record layouts it needs are declared here by hand.

use crate::app::{Clipboard, Pointer};
use crate::canvas::Canvas;
use crate::event::{Button, Event, Key, Mods};
use std::ffi::{CStr, CString, c_char, c_int, c_void};

#[repr(C)]
struct SdlWindow {
    _opaque: [u8; 0],
}

/// The start of `SDL_Surface`; the fields after `pixels` are not used.
#[repr(C)]
struct SdlSurface {
    flags: u32,
    format: *const SdlPixelFormat,
    w: c_int,
    h: c_int,
    pitch: c_int,
    pixels: *mut c_void,
}

/// The start of `SDL_PixelFormat`.
#[repr(C)]
struct SdlPixelFormat {
    format: u32,
}

/// `SDL_Event` is a 56-byte union. It is read as raw bytes at the offsets of
/// the fields needed, which avoids declaring every member.
#[repr(C, align(8))]
struct RawEvent {
    bytes: [u8; 64],
}

impl RawEvent {
    fn new() -> RawEvent {
        RawEvent { bytes: [0; 64] }
    }

    fn u8_at(&self, at: usize) -> u8 {
        self.bytes[at]
    }

    fn u16_at(&self, at: usize) -> u16 {
        u16::from_ne_bytes([self.bytes[at], self.bytes[at + 1]])
    }

    fn u32_at(&self, at: usize) -> u32 {
        u32::from_ne_bytes(self.bytes[at..at + 4].try_into().unwrap())
    }

    fn i32_at(&self, at: usize) -> i32 {
        self.u32_at(at) as i32
    }
}

#[link(name = "SDL2")]
unsafe extern "C" {
    fn SDL_Init(flags: u32) -> c_int;
    fn SDL_Quit();
    fn SDL_GetError() -> *const c_char;
    fn SDL_SetHint(name: *const c_char, value: *const c_char) -> c_int;
    fn SDL_CreateWindow(
        title: *const c_char,
        x: c_int,
        y: c_int,
        w: c_int,
        h: c_int,
        flags: u32,
    ) -> *mut SdlWindow;
    fn SDL_DestroyWindow(window: *mut SdlWindow);
    fn SDL_SetWindowTitle(window: *mut SdlWindow, title: *const c_char);
    fn SDL_SetWindowSize(window: *mut SdlWindow, w: c_int, h: c_int);
    fn SDL_GetWindowSize(window: *mut SdlWindow, w: *mut c_int, h: *mut c_int);
    fn SDL_SetWindowMinimumSize(window: *mut SdlWindow, w: c_int, h: c_int);
    fn SDL_GetWindowSurface(window: *mut SdlWindow) -> *mut SdlSurface;
    fn SDL_UpdateWindowSurface(window: *mut SdlWindow) -> c_int;
    fn SDL_CreateRGBSurfaceWithFormatFrom(
        pixels: *mut c_void,
        w: c_int,
        h: c_int,
        depth: c_int,
        pitch: c_int,
        format: u32,
    ) -> *mut SdlSurface;
    fn SDL_UpperBlit(
        src: *mut SdlSurface,
        src_rect: *const c_void,
        dst: *mut SdlSurface,
        dst_rect: *mut c_void,
    ) -> c_int;
    fn SDL_FreeSurface(surface: *mut SdlSurface);
    fn SDL_PollEvent(event: *mut RawEvent) -> c_int;
    fn SDL_WaitEventTimeout(event: *mut RawEvent, timeout: c_int) -> c_int;
    fn SDL_GetModState() -> c_int;
    fn SDL_StartTextInput();
    fn SDL_HasClipboardText() -> c_int;
    fn SDL_GetClipboardText() -> *mut c_char;
    fn SDL_SetClipboardText(text: *const c_char) -> c_int;
    fn SDL_free(memory: *mut c_void);
    fn SDL_CreateSystemCursor(id: c_int) -> *mut c_void;
    fn SDL_SetCursor(cursor: *mut c_void);
}

const SDL_INIT_VIDEO: u32 = 0x20;
const SDL_WINDOWPOS_UNDEFINED: c_int = 0x1FFF_0000;
const SDL_WINDOW_RESIZABLE: u32 = 0x20;
const SDL_PIXELFORMAT_RGB888: u32 = 0x1616_1804;
const SDL_PIXELFORMAT_ARGB8888: u32 = 0x1636_2004;
const SDL_SYSTEM_CURSOR_ARROW: c_int = 0;
const SDL_SYSTEM_CURSOR_IBEAM: c_int = 1;

const SDL_QUIT: u32 = 0x100;
const SDL_WINDOWEVENT: u32 = 0x200;
const SDL_KEYDOWN: u32 = 0x300;
const SDL_TEXTINPUT: u32 = 0x303;
const SDL_MOUSEMOTION: u32 = 0x400;
const SDL_MOUSEBUTTONDOWN: u32 = 0x401;
const SDL_MOUSEBUTTONUP: u32 = 0x402;
const SDL_MOUSEWHEEL: u32 = 0x403;
const SDL_WINDOWEVENT_EXPOSED: u8 = 3;
const SDL_WINDOWEVENT_SIZE_CHANGED: u8 = 6;
const SDL_MOUSEWHEEL_FLIPPED: u32 = 1;

const KMOD_SHIFT: u16 = 0x0003;
const KMOD_CTRL: u16 = 0x00C0;
// Only the left Alt: the right one is AltGr on many keyboards and types characters.
const KMOD_LALT: u16 = 0x0100;

/// Keys without a character have codes made of this bit plus a scancode.
const SCANCODE_BIT: i32 = 1 << 30;

fn mods_from(bits: u16) -> Mods {
    Mods {
        ctrl: bits & KMOD_CTRL != 0,
        shift: bits & KMOD_SHIFT != 0,
        alt: bits & KMOD_LALT != 0,
    }
}

fn key_from(sym: i32) -> Option<Key> {
    Some(match sym {
        8 => Key::Backspace,
        9 => Key::Tab,
        13 => Key::Enter,
        27 => Key::Escape,
        127 => Key::Delete,
        32..=126 => Key::Char((sym as u8 as char).to_ascii_lowercase()),
        _ if sym & SCANCODE_BIT != 0 => match sym & !SCANCODE_BIT {
            code @ 58..=69 => Key::F((code - 57) as u8),
            73 => Key::Insert,
            74 => Key::Home,
            75 => Key::PageUp,
            77 => Key::End,
            78 => Key::PageDown,
            79 => Key::Right,
            80 => Key::Left,
            81 => Key::Down,
            82 => Key::Up,
            84 => Key::Char('/'), // keypad divide
            86 => Key::Char('-'), // keypad minus
            87 => Key::Char('+'), // keypad plus
            88 => Key::Enter,     // keypad enter
            _ => return None,
        },
        _ => return None,
    })
}

fn button_from(button: u8) -> Option<Button> {
    match button {
        1 => Some(Button::Left),
        2 => Some(Button::Middle),
        3 => Some(Button::Right),
        _ => None,
    }
}

fn translate(raw: &RawEvent) -> Option<Event> {
    // SAFETY: reads the keyboard modifier state; SDL is initialised whenever events exist.
    let held = || mods_from(unsafe { SDL_GetModState() } as u16);
    match raw.u32_at(0) {
        SDL_QUIT => Some(Event::CloseRequest),
        SDL_WINDOWEVENT => match raw.u8_at(12) {
            SDL_WINDOWEVENT_SIZE_CHANGED => Some(Event::Resize {
                w: raw.i32_at(16),
                h: raw.i32_at(20),
            }),
            SDL_WINDOWEVENT_EXPOSED => Some(Event::Redraw),
            _ => None,
        },
        SDL_KEYDOWN => {
            let key = key_from(raw.i32_at(20))?;
            let mods = mods_from(raw.u16_at(24));
            // Closing a tab and quitting ask first when there are unsaved
            // changes, and the same keys again confirm. A key that is held
            // down repeats, and must not answer its own question.
            let repeated = raw.u8_at(13) != 0;
            if repeated && mods.ctrl && matches!(key, Key::Char('w' | 'q')) {
                return None;
            }
            Some(Event::Key { key, mods })
        }
        SDL_TEXTINPUT => {
            // Ctrl and Alt combinations are shortcuts, never text.
            let mods = held();
            if mods.ctrl || mods.alt {
                return None;
            }
            let bytes = &raw.bytes[12..44];
            let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
            Some(Event::Text(
                String::from_utf8_lossy(&bytes[..len]).into_owned(),
            ))
        }
        SDL_MOUSEMOTION => Some(Event::MouseMove {
            x: raw.i32_at(20),
            y: raw.i32_at(24),
        }),
        SDL_MOUSEBUTTONDOWN => button_from(raw.u8_at(16)).map(|button| Event::MouseDown {
            x: raw.i32_at(20),
            y: raw.i32_at(24),
            button,
            clicks: raw.u8_at(18),
            mods: held(),
        }),
        SDL_MOUSEBUTTONUP => button_from(raw.u8_at(16)).map(|button| Event::MouseUp {
            x: raw.i32_at(20),
            y: raw.i32_at(24),
            button,
        }),
        SDL_MOUSEWHEEL => {
            let flip = if raw.u32_at(24) == SDL_MOUSEWHEEL_FLIPPED {
                -1
            } else {
                1
            };
            Some(Event::Wheel {
                dx: raw.i32_at(16) * flip,
                dy: raw.i32_at(20) * flip,
                mods: held(),
            })
        }
        _ => None,
    }
}

fn last_error() -> String {
    // SAFETY: SDL_GetError always returns a valid NUL-terminated string.
    unsafe {
        CStr::from_ptr(SDL_GetError())
            .to_string_lossy()
            .into_owned()
    }
}

fn c_string(text: &str) -> CString {
    CString::new(text.replace('\0', "")).expect("NULs were removed")
}

pub struct Window {
    window: *mut SdlWindow,
    arrow: *mut c_void,
    ibeam: *mut c_void,
    title: String,
    pointer: Pointer,
}

impl Window {
    pub fn open(title: &str, w: i32, h: i32) -> Result<Window, String> {
        // SAFETY: plain calls into SDL with valid NUL-terminated strings; every
        // returned pointer is checked before use.
        unsafe {
            // Leave desktop effects on; SDL turns them off by default as if it were a game.
            SDL_SetHint(
                c"SDL_VIDEO_X11_NET_WM_BYPASS_COMPOSITOR".as_ptr(),
                c"0".as_ptr(),
            );
            // Copy pixels straight to the window. Left alone, SDL may route them
            // through an OpenGL texture, which costs a GL context, extra threads
            // and CPU time for nothing here.
            SDL_SetHint(c"SDL_FRAMEBUFFER_ACCELERATION".as_ptr(), c"0".as_ptr());
            // The click that brings the window to the front also places the cursor.
            SDL_SetHint(c"SDL_MOUSE_FOCUS_CLICKTHROUGH".as_ptr(), c"1".as_ptr());
            if SDL_Init(SDL_INIT_VIDEO) != 0 {
                return Err(format!("cannot start the display: {}", last_error()));
            }
            let window = SDL_CreateWindow(
                c_string(title).as_ptr(),
                SDL_WINDOWPOS_UNDEFINED,
                SDL_WINDOWPOS_UNDEFINED,
                w,
                h,
                SDL_WINDOW_RESIZABLE,
            );
            if window.is_null() {
                let error = last_error();
                SDL_Quit();
                return Err(format!("cannot open a window: {error}"));
            }
            SDL_SetWindowMinimumSize(window, 240, 120);
            SDL_StartTextInput();
            Ok(Window {
                window,
                arrow: SDL_CreateSystemCursor(SDL_SYSTEM_CURSOR_ARROW),
                ibeam: SDL_CreateSystemCursor(SDL_SYSTEM_CURSOR_IBEAM),
                title: title.to_string(),
                pointer: Pointer::Arrow,
            })
        }
    }

    pub fn size(&self) -> (i32, i32) {
        let (mut w, mut h) = (0, 0);
        // SAFETY: the window is alive and the pointers are to local integers.
        unsafe { SDL_GetWindowSize(self.window, &mut w, &mut h) };
        (w, h)
    }

    pub fn set_size(&mut self, w: i32, h: i32) {
        // SAFETY: the window is alive.
        unsafe { SDL_SetWindowSize(self.window, w, h) };
    }

    pub fn set_title(&mut self, title: &str) {
        if title != self.title {
            self.title = title.to_string();
            // SAFETY: the window is alive and the string is NUL-terminated.
            unsafe { SDL_SetWindowTitle(self.window, c_string(title).as_ptr()) };
        }
    }

    pub fn set_pointer(&mut self, pointer: Pointer) {
        if pointer != self.pointer {
            self.pointer = pointer;
            let cursor = match pointer {
                Pointer::Arrow => self.arrow,
                Pointer::Text => self.ibeam,
            };
            if !cursor.is_null() {
                // SAFETY: the cursor came from SDL_CreateSystemCursor and is never freed.
                unsafe { SDL_SetCursor(cursor) };
            }
        }
    }

    /// Copies the canvas to the window.
    pub fn present(&mut self, canvas: &Canvas) {
        // SAFETY: the window surface belongs to SDL and stays valid until the
        // window is resized or destroyed, neither of which happens during this
        // call. Rows are copied only within both the surface and the canvas.
        unsafe {
            let surface = SDL_GetWindowSurface(self.window);
            if surface.is_null() {
                return;
            }
            let s = &*surface;
            let format = (*s.format).format;
            if format == SDL_PIXELFORMAT_RGB888 || format == SDL_PIXELFORMAT_ARGB8888 {
                let w = s.w.min(canvas.w).max(0) as usize;
                let h = s.h.min(canvas.h).max(0) as usize;
                for y in 0..h {
                    let from = canvas.px.as_ptr().add(y * canvas.w as usize);
                    let to = (s.pixels as *mut u8).add(y * s.pitch as usize) as *mut u32;
                    std::ptr::copy_nonoverlapping(from, to, w);
                }
            } else {
                // Some other pixel layout: let SDL convert.
                let pixels = canvas.px.as_ptr() as *mut c_void;
                let ours = SDL_CreateRGBSurfaceWithFormatFrom(
                    pixels,
                    canvas.w,
                    canvas.h,
                    32,
                    canvas.w * 4,
                    SDL_PIXELFORMAT_RGB888,
                );
                if !ours.is_null() {
                    SDL_UpperBlit(ours, std::ptr::null(), surface, std::ptr::null_mut());
                    SDL_FreeSurface(ours);
                }
            }
            SDL_UpdateWindowSurface(self.window);
        }
    }

    /// Waits up to `timeout_ms` (forever if `None`) for input, then returns
    /// everything that has arrived. Empty when the time ran out.
    pub fn wait_events(&mut self, timeout_ms: Option<u64>) -> Vec<Event> {
        let mut raw = RawEvent::new();
        let timeout = timeout_ms.map_or(-1, |ms| ms.min(60_000) as c_int);
        // SAFETY: SDL writes at most 56 bytes into the 64-byte, 8-aligned buffer.
        if unsafe { SDL_WaitEventTimeout(&mut raw, timeout) } == 0 {
            return Vec::new();
        }
        let mut events: Vec<Event> = translate(&raw).into_iter().collect();
        events.extend(self.poll_events());
        events
    }

    /// Everything that has arrived, without waiting.
    pub fn poll_events(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        let mut raw = RawEvent::new();
        // SAFETY: as in `wait_events`.
        while unsafe { SDL_PollEvent(&mut raw) } != 0 {
            events.extend(translate(&raw));
        }
        events
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: the window was created by SDL_CreateWindow and is destroyed once.
        unsafe {
            SDL_DestroyWindow(self.window);
            SDL_Quit();
        }
    }
}

/// The most text handed to the system clipboard. SDL passes clipboard text to
/// the X server in a single request, and one larger than the server accepts
/// (16 MB on common servers) ends the whole program, so stay well below that.
const CLIPBOARD_LIMIT: usize = 4 << 20;

/// The system clipboard. Only usable while a `Window` is open.
pub struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn get(&mut self) -> Option<String> {
        // SAFETY: SDL returns a NUL-terminated string that we own and must
        // free with SDL_free.
        unsafe {
            if SDL_HasClipboardText() == 0 {
                return None;
            }
            let text = SDL_GetClipboardText();
            if text.is_null() {
                return None;
            }
            let copy = CStr::from_ptr(text).to_string_lossy().into_owned();
            SDL_free(text as *mut c_void);
            if copy.is_empty() { None } else { Some(copy) }
        }
    }

    fn set(&mut self, text: &str) -> bool {
        let fits = text.len() <= CLIPBOARD_LIMIT;
        // SAFETY: the string is NUL-terminated and SDL copies it.
        let stored =
            unsafe { SDL_SetClipboardText(c_string(if fits { text } else { "" }).as_ptr()) } == 0;
        fits && stored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(kind: u32, fill: impl Fn(&mut [u8; 64])) -> RawEvent {
        let mut event = RawEvent::new();
        event.bytes[0..4].copy_from_slice(&kind.to_ne_bytes());
        fill(&mut event.bytes);
        event
    }

    #[test]
    fn key_codes_map_to_keys() {
        assert_eq!(key_from(13), Some(Key::Enter));
        assert_eq!(key_from('a' as i32), Some(Key::Char('a')));
        assert_eq!(key_from('=' as i32), Some(Key::Char('=')));
        assert_eq!(key_from('/' as i32), Some(Key::Char('/')));
        assert_eq!(
            key_from(SCANCODE_BIT | 84),
            Some(Key::Char('/')),
            "keypad /"
        );
        assert_eq!(key_from(SCANCODE_BIT | 80), Some(Key::Left));
        assert_eq!(key_from(SCANCODE_BIT | 58), Some(Key::F(1)));
        assert_eq!(key_from(SCANCODE_BIT | 69), Some(Key::F(12)));
        assert_eq!(
            key_from(SCANCODE_BIT | 225),
            None,
            "shift on its own is not a key press we act on"
        );
        assert_eq!(
            mods_from(0x0040 | 0x0002),
            Mods {
                ctrl: true,
                shift: true,
                alt: false
            }
        );
        assert_eq!(
            mods_from(0x0200 | 0x1000),
            Mods::NONE,
            "AltGr and NumLock are not modifiers"
        );
    }

    #[test]
    fn events_are_read_from_their_fields() {
        let key = raw(SDL_KEYDOWN, |b| {
            b[20..24].copy_from_slice(&(SCANCODE_BIT | 82).to_ne_bytes());
            b[24..26].copy_from_slice(&0x0001u16.to_ne_bytes());
        });
        assert_eq!(
            translate(&key),
            Some(Event::Key {
                key: Key::Up,
                mods: Mods::SHIFT
            })
        );

        // A held key repeats, except the two that confirm a discard.
        let held = |sym: i32, repeat: u8| {
            translate(&raw(SDL_KEYDOWN, |b| {
                b[13] = repeat;
                b[20..24].copy_from_slice(&sym.to_ne_bytes());
                b[24..26].copy_from_slice(&0x0040u16.to_ne_bytes());
            }))
        };
        let ctrl = |c: char| {
            Some(Event::Key {
                key: Key::Char(c),
                mods: Mods::CTRL,
            })
        };
        assert_eq!(held('w' as i32, 0), ctrl('w'));
        assert_eq!(held('w' as i32, 1), None);
        assert_eq!(held('q' as i32, 1), None);
        assert_eq!(held('v' as i32, 1), ctrl('v'));

        let text = raw(SDL_TEXTINPUT, |b| {
            b[12..15].copy_from_slice("éx".as_bytes())
        });
        assert_eq!(translate(&text), Some(Event::Text("éx".to_string())));

        let moved = raw(SDL_MOUSEMOTION, |b| {
            b[20..24].copy_from_slice(&321i32.to_ne_bytes());
            b[24..28].copy_from_slice(&(-4i32).to_ne_bytes());
        });
        assert_eq!(translate(&moved), Some(Event::MouseMove { x: 321, y: -4 }));

        let resized = raw(SDL_WINDOWEVENT, |b| {
            b[12] = SDL_WINDOWEVENT_SIZE_CHANGED;
            b[16..20].copy_from_slice(&800i32.to_ne_bytes());
            b[20..24].copy_from_slice(&600i32.to_ne_bytes());
        });
        assert_eq!(translate(&resized), Some(Event::Resize { w: 800, h: 600 }));
        assert_eq!(translate(&raw(SDL_QUIT, |_| {})), Some(Event::CloseRequest));
        assert_eq!(
            translate(&raw(0x301, |_| {})),
            None,
            "key releases are ignored"
        );
    }
}
