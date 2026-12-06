//! n4-office standalone: the office on its own background layer surface (the library is src/lib.rs; gplasma embeds
//! the same view in its wallpaper window with `--features office`).
fn main() {
    if let Some(a) = std::env::args().nth(1) && n4_office::cli(&a) { return; }
    n4_office::run();
}
