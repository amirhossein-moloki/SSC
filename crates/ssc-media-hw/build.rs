fn main() {
    println!("cargo:rerun-if-changed=native/ssc_nvenc.c");
    println!("cargo:rerun-if-changed=third_party/nv-codec-headers/nvEncodeAPI.h");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        cc::Build::new()
            .file("native/ssc_nvenc.c")
            .include("third_party/nv-codec-headers")
            .warnings(false)
            .compile("ssc_nvenc");
    }
}
