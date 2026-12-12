//! Build script: the QA guard of `lib.rs`. With the `qa` feature a release build honours the
//! Nexus test overrides (a loopback API base, another credential target); such a build must
//! never ship, so it fails to compile unless `DXMOD_ALLOW_QA_RELEASE=1` marks a QA build on
//! purpose (cfg `dxmod_qa_release_allowed`).

fn main() {
    println!("cargo::rustc-check-cfg=cfg(dxmod_qa_release_allowed)");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=DXMOD_ALLOW_QA_RELEASE");
    if std::env::var("DXMOD_ALLOW_QA_RELEASE").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=dxmod_qa_release_allowed");
    }
}
