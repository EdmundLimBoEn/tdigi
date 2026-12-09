fn main() {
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
