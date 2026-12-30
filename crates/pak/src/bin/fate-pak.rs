//! Builds `fate.pak`: `fate-tools pak` without the rest of `fate-tools`.

fn main() -> anyhow::Result<()> {
    fate_pak::cli::run(std::env::args().skip(1).collect())
}
