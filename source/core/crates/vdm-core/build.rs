fn main() {
    println!("cargo:rerun-if-changed=res/vdmcore.rc");
    println!("cargo:rerun-if-changed=res/vdmcore.manifest");
    println!("cargo:rerun-if-changed=../../../assets/velocity.ico");
    embed_resource::compile("res/vdmcore.rc", embed_resource::NONE)
        .manifest_required()
        .expect("embedding vdmcore resources (icon, manifest) failed");
}
