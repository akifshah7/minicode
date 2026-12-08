# Working in this repo

- Keep everything inside this folder. No files, sample data, scripts or builds in `/tmp` or the home folder. Use `scratch/` (git-ignored) for throwaway files and test data, keep it under 40 MB, and empty it when you are done.
- Build with `cargo build --offline` (output stays in `target/`), test with `cargo test --offline`, and run the program from `target/`.
- This machine is offline. Nothing can be installed or downloaded; `LIBRARIES.md` lists what is here.
- There is no real screen. Start anything that opens a window under `xvfb-run -a`, and never leave a window waiting for input: drive it with the program's own script mode or `xdotool`, with a time limit.
- Do not read files outside this folder, including saved command output under `~/.local`. If output was cut off, run the command again with less output (`| head`, `| tail`, `| grep`).
- Before every reply ends, `scratch/` must be empty again and nothing you started may still be running: no test, benchmark, window or `Xvfb` left in the background, and no data files left behind. A file left there, or still being written, spoils the whole session.
