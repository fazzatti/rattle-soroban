fn main() {
    let object = std::env::var("RATTLE_OBJECT").expect("build with rattle-soroban");
    println!("cargo:rerun-if-env-changed=RATTLE_OBJECT");
    println!("cargo:rerun-if-changed={object}");
    println!("cargo:rustc-cdylib-link-arg={object}");
    println!("cargo:rustc-cdylib-link-arg=-zstack-size=65536");
}
