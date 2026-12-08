//! Input as the editor sees it, whether it came from the real keyboard and
//! mouse or from a script.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Mods {
    pub const NONE: Mods = Mods {
        ctrl: false,
        shift: false,
        alt: false,
    };
    #[cfg(test)]
    pub const SHIFT: Mods = Mods {
        ctrl: false,
        shift: true,
        alt: false,
    };
    #[cfg(test)]
    pub const CTRL: Mods = Mods {
        ctrl: true,
        shift: false,
        alt: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// A key that types a character, named by the unshifted, lower-case
    /// character. Used for shortcuts; typed text arrives as `Event::Text`.
    Char(char),
    Enter,
    Backspace,
    Delete,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    F(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Key {
        key: Key,
        mods: Mods,
    },
    /// Text produced by the keyboard, after the keyboard layout is applied.
    Text(String),
    /// `clicks` is 1 for a single click, 2 for a double click, and so on.
    MouseDown {
        x: i32,
        y: i32,
        button: Button,
        clicks: u8,
        mods: Mods,
    },
    MouseUp {
        x: i32,
        y: i32,
        button: Button,
    },
    MouseMove {
        x: i32,
        y: i32,
    },
    /// Wheel notches: `dy` positive is away from the user (towards the start
    /// of the text), `dx` positive is to the right.
    Wheel {
        dx: i32,
        dy: i32,
        mods: Mods,
    },
    Resize {
        w: i32,
        h: i32,
    },
    /// The window needs to be drawn again.
    Redraw,
    /// Time has passed with no input.
    Tick,
    /// The user asked to close the window.
    CloseRequest,
}
