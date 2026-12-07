use std::env;

fn main() {
    let os =
        env::var("CARGO_CFG_TARGET_OS").expect("cargo sets CARGO_CFG_TARGET_OS for build scripts");
    println!("cargo:rerun-if-changed=src/frame.h");
    let mut build = cc::Build::new();
    if env::var_os("CARGO_FEATURE_DIAGNOSTICS").is_some() {
        build.define("SOKSAK_DIAGNOSTICS", "1");
    }
    build.warnings_into_errors(true).include("src");
    // The compiler of the msvc target is cl, which reads /W4 and not -Wall; its -Wall is /Wall, which warns on the
    // headers of the Windows SDK.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        build.flag("/W4");
    } else {
        build.flag("-Wall");
    }

    if os == "macos" {
        println!("cargo:rerun-if-changed=src/platform/darwin/frame.m");
        build
            .file("src/platform/darwin/frame.m")
            .flag("-fobjc-arc")
            .compile("frame");

        // Links the framework and objc.
        println!("cargo:rustc-link-lib=objc");
        println!("cargo:rustc-link-lib=framework=IOSurface");
        println!("cargo:rustc-link-lib=framework=CoreGraphics");
        println!("cargo:rustc-link-lib=framework=CoreText");
        println!("cargo:rustc-link-lib=framework=ImageIO");
        println!("cargo:rustc-link-lib=framework=CoreFoundation");
        println!("cargo:rustc-link-lib=framework=Foundation");
    } else if os == "linux" {
        println!("cargo:rerun-if-changed=src/platform/linux/frame.c");
        // pkg-config prints the link libraries of each package and gives its include folders to the C build.
        for package in ["pangocairo", "fontconfig", "gdk-pixbuf-2.0"] {
            let library = match pkg_config::Config::new().probe(package) {
                Ok(library) => library,
                Err(error) => {
                    panic!("the frame of Linux needs the development files of {package}: {error}")
                }
            };
            for folder in library.include_paths {
                build.include(folder);
            }
        }
        build.file("src/platform/linux/frame.c").compile("frame");
        // frame.c calls ceil and the other functions of the math library.
        println!("cargo:rustc-link-lib=m");
    } else if os == "windows" {
        println!("cargo:rerun-if-changed=src/platform/windows/frame.c");
        // C11 makes the initializers of frame.c standard C, which cl otherwise reports as extensions under /W4.
        build
            .file("src/platform/windows/frame.c")
            .std("c11")
            .compile("frame");
        // GDI draws the frame into its section, Uniscribe shapes the text, AlphaBlend paints the inline images, and the
        // Windows Imaging Component, which COM creates, decodes them.
        for library in ["gdi32", "usp10", "msimg32", "ole32", "windowscodecs"] {
            println!("cargo:rustc-link-lib={library}");
        }
    } else {
        panic!("vt-core draws frames on macos, linux and windows, not on {os}");
    }
}
