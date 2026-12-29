fn main() {
    if std::env::var("TARGET").unwrap_or_default().starts_with("thumb") {
        println!("cargo:rustc-link-search={}", std::env::var("CARGO_MANIFEST_DIR").unwrap());
        println!("cargo:rustc-link-arg=-Tlink.x");
    }
    if std::env::var_os("CARGO_FEATURE_UNIFIED").is_some() {
        println!("cargo:rerun-if-changed=memory-flash.x");
        println!("cargo:rustc-link-arg=-Tmemory-flash.x");
    } else {
        println!("cargo:rerun-if-changed=memory.x");
    }
    if std::env::var_os("CARGO_FEATURE_SELECTED_WRITER").is_some() {
        use sha2::{Digest, Sha256};
        let mut firmware = Sha256::new();
        for name in ["main.rs", "unified.rs", "operations.rs", "reader.rs", "selected.rs", "job.rs", "sequence.rs", "protocol.rs", "image.rs", "upload.rs"] {
            println!("cargo:rerun-if-changed={name}");
            firmware.update(name.as_bytes());
            firmware.update(std::fs::read(name).expect("firmware source missing"));
        }
        let firmware_hash = firmware.finalize();
        let firmware_hash: &[u8] = &firmware_hash;
        println!("cargo:rerun-if-changed=memory.x");
        println!("cargo:rerun-if-changed=synthetic-stock.bin");
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        std::fs::write(out.join("firmware.rs"), format!("pub const FIRMWARE_HASH: [u8; 32] = {firmware_hash:?};")).expect("write firmware hash");
    }
}
