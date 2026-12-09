fn main() {
    // Spotify's official logo, if it has been added (see ui/brand/README.md)
    println!("cargo::rustc-check-cfg=cfg(spotify_logo_png)");
    println!("cargo::rustc-check-cfg=cfg(spotify_logo_svg)");
    println!("cargo:rerun-if-changed=ui/brand");
    if std::path::Path::new("ui/brand/spotify-logo.png").exists() {
        println!("cargo:rustc-cfg=spotify_logo_png");
    } else if std::path::Path::new("ui/brand/spotify-logo.svg").exists() {
        println!("cargo:rustc-cfg=spotify_logo_svg");
    }

    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint build failed");

    // Windows: put the app icon into the .exe
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("packaging/glovebox.ico");
        res.set("ProductName", "Glovebox");
        res.set("FileDescription", "Glovebox");
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't embed the Windows icon: {e}");
        }
    }
}
