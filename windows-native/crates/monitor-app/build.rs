fn main() {
    println!("cargo:rerun-if-changed=resources.rc");
    println!("cargo:rerun-if-changed=../../assets/tray_icon.ico");
    embed_resource::compile("resources.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
