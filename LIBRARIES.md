# What is on this machine

Nothing can be downloaded, so this is the full list. These are options, not decisions.

- Rust 1.100 with its standard library and cargo, and nothing else: no crates at all, and cargo cannot reach the network (`cargo build --offline`, `cargo test --offline`)
- SDL2 2.30 (the C library, `pkg-config sdl2`): windows, mouse and keyboard events, putting pixels on screen; there is no Rust crate for it, so the few functions needed are declared by hand (`unsafe extern "C"`, linked with `-lSDL2`)
- Xlib headers, if SDL2 is not wanted
- zlib is installed (`-lz`)
- No test library, no image library, no font library and no fonts to load: text on screen is drawn from a font kept in the code
- No other code editor with a window to compare against

For trying the program without a real screen: `xvfb-run`, `xdotool` (mouse and keys), `xwd` and ImageMagick `convert` (screenshots).

The text buffer, the drawing of text, the syntax colouring, the search and everything else that is the point of the program is written by hand.
