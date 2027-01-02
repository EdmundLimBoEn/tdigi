fn main() {
    build_vail();
    println!("cargo:rerun-if-changed=vendor/olivia");
    cc::Build::new()
        .cpp(true)
        .std("c++14")
        .define("_USE_MATH_DEFINES", None)
        .warnings(false)
        .opt_level(2)
        .file("vendor/olivia/rx.cpp")
        .compile("tdigi_olivia_rx");
}

fn build_vail() {
    println!("cargo:rerun-if-changed=vendor/vail");
    let mut build = cc::Build::new();
    if build.get_compiler().is_like_clang() {
        // jch.c tests a compile-time tuning constant in its slope search.
        build.flag("-Wno-constant-logical-operand");
    }
    if build.get_compiler().is_like_msvc() {
        build.flag("/std:c11").flag("/utf-8");
    } else {
        build.std("c99");
    }
    for unit in [
        "bcm", "chr", "cvd", "fe", "filt", "iq", "jbm", "jch", "jsd", "lng", "msg", "seg", "sig",
        "sigext", "spd", "sta", "wrd",
    ] {
        build.file(format!("vendor/vail/src/{unit}.c"));
    }
    build
        .file("vendor/vail/receiver.c")
        .opt_level(2)
        .compile("tdigi_vail");
}
