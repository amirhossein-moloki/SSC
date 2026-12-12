fn main() {
    println!("cargo:rerun-if-changed=native/ssc_nvenc.c");
    println!("cargo:rerun-if-changed=native/ssc_nvenc_cuda.c");
    println!("cargo:rerun-if-changed=native/ssc_nvdec_cuda.c");
    println!("cargo:rerun-if-changed=native/ssc_gl_presenter.c");
    println!("cargo:rerun-if-changed=third_party/nv-codec-headers/nvEncodeAPI.h");
    println!("cargo:rerun-if-changed=third_party/nv-codec-headers/dynlink_cuviddec.h");
    println!("cargo:rerun-if-changed=third_party/nv-codec-headers/dynlink_nvcuvid.h");
    println!("cargo:rerun-if-env-changed=SSC_SKIP_NATIVE");
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => {
            // Type-check-only escape hatch for hosts without the NVENC C shim
            // toolchain (cross `cargo check`); linking a real build still needs
            // the shim, so shipping builds must never set this.
            if std::env::var("SSC_SKIP_NATIVE").as_deref() == Ok("1") {
                println!(
                    "cargo:warning=SSC_SKIP_NATIVE=1: ssc_nvenc C shim not compiled (check-only)"
                );
                return;
            }
            cc::Build::new()
                .file("native/ssc_nvenc.c")
                .include("third_party/nv-codec-headers")
                .warnings(false)
                .compile("ssc_nvenc");
        }
        Ok("linux") => {
            cc::Build::new()
                .file("native/ssc_nvenc_cuda.c")
                .include("third_party/nv-codec-headers")
                .warnings(false)
                .compile("ssc_nvenc_cuda");
            cc::Build::new()
                .file("native/ssc_nvdec_cuda.c")
                .include("third_party/nv-codec-headers")
                .warnings(false)
                .compile("ssc_nvdec_cuda");
            // ADR-031: CUDA↔OpenGL presenter; libGL/libcuda are dlopen'd at
            // runtime so the binary still starts without a GL/CUDA stack.
            cc::Build::new()
                .file("native/ssc_gl_presenter.c")
                .warnings(false)
                .compile("ssc_gl_presenter");
            // libcuda / libnvidia-encode are dlopen'd at runtime so the binary
            // still starts on machines without a NVIDIA driver (JPEG fallback).
            println!("cargo:rustc-link-lib=dl");
        }
        _ => {}
    }
}
