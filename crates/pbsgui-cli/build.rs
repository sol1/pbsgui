fn main() {
    println!("cargo:rerun-if-env-changed=PBSGUI_BUILD");
    // The guided async command tree exceeds the default 1 MiB Windows console
    // stack in debug builds. Reserve the same 8 MiB used by typical Unix mains;
    // Windows commits pages on demand. Integration tests exercise the real exe.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg-bin=pbsgui-cli=/STACK:8388608");
    }
}
