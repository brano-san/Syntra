fn main() -> std::io::Result<()> {
    for (module, method, flag) in [("shell", "fn request_clipboard(", "melro_async_shell"), ("text", "fn atlas_full(", "melro_atlas_full")] {
        let path = format!("../melro-gfx/src/{module}.rs");
        println!("cargo:rerun-if-changed={path}");
        println!("cargo:rustc-check-cfg=cfg({flag})");
        if std::fs::read_to_string(path)?.contains(method) {
            println!("cargo:rustc-cfg={flag}");
        }
    }
    Ok(())
}
