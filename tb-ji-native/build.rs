use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    println!("cargo:rerun-if-changed=src/video.c");
    println!("cargo:rerun-if-changed=src/recycle.cpp");
    println!("cargo:rerun-if-changed=src/font.cpp");
    assert_eq!(env::var("TARGET").as_deref(), Ok("x86_64-pc-windows-msvc"));
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    let icon = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("tb-ji-icon.res");
    let status = Command::new("rc.exe")
        .arg("/nologo")
        .arg("/fo")
        .arg(&icon)
        .arg("app.rc")
        .status()
        .expect("run rc.exe from the MSVC build environment");
    assert!(status.success(), "compile app.rc: {status}");
    println!("cargo:rustc-link-arg-bin=tb-ji-native={}", icon.display());
    let ffmpeg = PathBuf::from(
        env::var_os("FFMPEG_DIR").expect("set FFMPEG_DIR to the x64 FFmpeg shared SDK"),
    );
    let include = ffmpeg.join("include");
    let lib = ffmpeg.join("lib");
    assert!(
        include.join("libavcodec/avcodec.h").is_file(),
        "missing FFmpeg headers in {}",
        include.display()
    );
    assert!(
        lib.join("avcodec.lib").is_file(),
        "missing FFmpeg MSVC import libraries in {}",
        lib.display()
    );
    cc::Build::new()
        .file("src/video.c")
        .include(include)
        .compile("tbji_video");
    cc::Build::new()
        .cpp(true)
        .files(["src/recycle.cpp", "src/font.cpp"])
        .compile("tbji_windows");
    for library in ["ole32", "shell32", "uuid", "dwrite"] {
        println!("cargo:rustc-link-lib={library}");
    }
    println!("cargo:rustc-link-search=native={}", lib.display());
    for library in ["avformat", "avcodec", "swscale", "avutil"] {
        println!("cargo:rustc-link-lib=dylib={library}");
    }
}
