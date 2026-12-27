//! Every part of jelly-ui in every state, and a check for apps made of them.
//!
//! - `jelly-gallery`: the parts. A click on a name copies the code that made it.
//! - `jelly-gallery --check <program>`: starts the app out of sight and says
//!   what it misses. Needs `jelly` (or `JELLY=/path/to/jelly`) and `dbus-daemon`.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((first, program)) if first == "--check" => {
            std::process::exit(jelly_ui::check::run(program))
        }
        _ => jelly_ui::parts::run(),
    }
}
