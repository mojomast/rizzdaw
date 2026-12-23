//! R-PERF-01..05 measurements. See docs/evidence/T-31.md for the protocol.

mod engine;
mod fixture;
mod forge;
mod matrix;
#[cfg(feature = "ui")]
mod playback;
mod render;
#[cfg(feature = "ui")]
mod ui;

use std::path::Path;

use anyhow::{Result, bail};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [cmd] if cmd == "forge" => forge::run(),
        [cmd] if cmd == "forge-profile" => forge::profile::run(),
        [cmd, case, mode] if cmd == "matrix" => {
            matrix::run(&case.to_string_lossy(), &mode.to_string_lossy())
        }
        #[cfg(feature = "ui")]
        [cmd, dir] if cmd == "ui" => ui::run(Some(Path::new(dir))),
        #[cfg(feature = "ui")]
        [cmd] if cmd == "shell" => ui::run(None),
        [cmd, dir] if cmd == "generate" => fixture::generate(Path::new(dir)),
        [cmd, dir] if cmd == "generate-inspire" => fixture::generate_inspire(Path::new(dir)),
        [cmd, dir, cli] if cmd == "render" => render::run(Path::new(dir), Path::new(cli)),
        [cmd, dir] if cmd == "engine" => engine::run(Path::new(dir), 600),
        [cmd, dir, seconds] if cmd == "engine" => {
            engine::run(Path::new(dir), seconds.to_string_lossy().parse()?)
        }
        [cmd, dir] if cmd == "churn" => engine::churn(Path::new(dir), 128),
        [cmd, dir, iterations] if cmd == "churn" => {
            engine::churn(Path::new(dir), iterations.to_string_lossy().parse()?)
        }
        _ => bail!(
            "usage: rizz-perf generate NEW_DIR | generate-inspire NEW_DIR | render DIR CLI | engine DIR [SECONDS] | churn DIR [ITERATIONS] | forge | forge-profile | matrix CASE scan|index (via matrix.py)\nwith --features ui: ui DIR | shell"
        ),
    }
}
