//! `Trix.exe --share`, with a Discord that is on this computer, and a Steam that is the
//! same. For the tests: what ships can only speak to the real ones.

fn main() {
    let base = std::env::var("TRIX_OUR_DISCORD").expect("where the Discord of the test is");
    let discord = trix_share::Discord::at(&base).in_a_hurry();
    trix_share::run_with(&discord, &trix_share::Steam::at(&base))
}
