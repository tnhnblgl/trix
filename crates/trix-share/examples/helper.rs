//! `Trix.exe --share`, with a Discord that is on this computer. For the tests:
//! what ships can only speak to the real one.

fn main() {
    let base = std::env::var("TRIX_OUR_DISCORD").expect("where the Discord of the test is");
    trix_share::run_with(&trix_share::Discord::at(&base).in_a_hurry())
}
