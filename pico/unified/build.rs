fn main() {
    println!("cargo:rerun-if-env-changed=PICO_PERSISTENT_FLASH");
    let persistent = std::env::var_os("PICO_PERSISTENT_FLASH").is_some();
    if std::env::var_os("CARGO_FEATURE_UNIFIED").is_some() && persistent {
        println!("cargo:rerun-if-changed=memory-flash.x");
        println!("cargo:rustc-link-arg=-Tmemory-flash.x");
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=memory-default.x");
    println!("cargo:rerun-if-changed=memory-persistent.x");
    let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let memory = if persistent { "memory-persistent.x" } else { "memory-default.x" };
    std::fs::copy(manifest.join(memory), out.join("memory.x")).unwrap();
    if std::env::var("TARGET").unwrap_or_default().starts_with("thumb") {
        println!("cargo:rustc-link-search={}", out.display());
    }
    if std::env::var("TARGET").unwrap_or_default().starts_with("thumb") {
        println!("cargo:rustc-link-search={}", std::env::var("CARGO_MANIFEST_DIR").unwrap());
        println!("cargo:rustc-link-arg=-T{}", out.join("memory.x").display());
        println!("cargo:rustc-link-arg=-Tlink.x");
    }
    println!("cargo:rerun-if-changed=memory.x");
    if std::env::var_os("CARGO_FEATURE_SELECTED_WRITER").is_some() {
        use sha2::{Digest, Sha256};
        let mut firmware = Sha256::new();
        for name in ["main.rs", "unified.rs", "operations.rs", "reader.rs", "selected.rs", "job.rs", "sequence.rs", "protocol.rs", "image.rs"] {
            println!("cargo:rerun-if-changed={name}");
            firmware.update(name.as_bytes());
            firmware.update(std::fs::read(name).expect("firmware source missing"));
        }
        let firmware_hash = firmware.finalize();
        let firmware_hash: &[u8] = &firmware_hash;
        let source = std::env::var("SELECTED_SOURCE").expect("SELECTED_SOURCE is required");
        let hash = std::env::var("SELECTED_SHA").expect("SELECTED_SHA is required");
        let from = std::env::var("SELECTED_FROM_SHA").ok();
        let backup = std::env::var_os("BACKUP_DIR").map(std::path::PathBuf::from);
        println!("cargo:rerun-if-env-changed=BACKUP_DIR");
        println!("cargo:rerun-if-env-changed=SELECTED_SOURCE");
        println!("cargo:rerun-if-env-changed=SELECTED_SHA");
        println!("cargo:rerun-if-env-changed=SELECTED_FROM_SHA");
        println!("cargo:rerun-if-changed={source}");
        fn parse(hash: &str) -> [u8; 32] {
            assert_eq!(hash.len(), 64, "SHA-256 must have 64 hex digits");
            let mut parsed = [0u8; 32];
            for (i, b) in parsed.iter_mut().enumerate() {
                *b = u8::from_str_radix(&hash[i * 2..i * 2 + 2], 16).expect("invalid SHA-256 hex");
            }
            parsed
        }
        let parsed = parse(&hash);
        let from = from.as_deref().map(parse);
        let image = std::fs::read(&source).expect("selected source is missing");
        assert_eq!(image.len(), 4096, "selected source must be exactly 4096 bytes");
        assert!(image.chunks_exact(2).all(|b| b[1] & 0xc0 == 0), "selected source has non-14-bit words");
        assert_eq!(&Sha256::digest(&image)[..], &parsed, "selected source SHA-256 mismatch");
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        std::fs::write(out.join("selected-image.bin"), image).expect("write selected image");
        fn backup_file(path: &std::path::Path, length: usize) -> Vec<u8> {
            let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("missing backup {}: {e}", path.display()));
            assert_eq!(bytes.len(), length, "wrong backup length for {}", path.display());
            bytes
        }
        let (stock, cfg, info, ee) = if let Some(backup) = backup.as_ref() {
            (backup_file(&backup.join("rom.bin"), 4096), backup_file(&backup.join("config.bin"), 16), backup_file(&backup.join("info.bin"), 32), backup_file(&backup.join("eeprom.bin"), 128))
        } else {
            let mut stock = vec![0u8; 4096]; stock[0] = 0x0a; stock[1] = 0x18; stock[8] = 1;
            let cfg = [0x1000u16, 0x2000, 0, 1, 2, 3, 4, 0x52].iter().flat_map(|w| w.to_le_bytes()).collect();
            let mut info = [0u16; 16]; info[8] = 0x0fa0; info[10] = 0x0019; info[13] = 0x00aa; info[14] = 4; info[15] = 1;
            (stock, cfg, info.iter().flat_map(|w| w.to_le_bytes()).collect(), vec![0xff; 128])
        };
        assert!(stock.chunks_exact(2).all(|b| b[1] & 0xc0 == 0), "stock has non-14-bit words");
        fn words(data: &[u8]) -> Vec<u16> { data.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect() }
        let config = words(&cfg); let row = words(&info);
        assert!(config.iter().chain(&row).all(|&w| w <= 0x3fff), "config/info has non-14-bit values");
        let trim = config[2] & 0x1e00;
        assert!(trim == config[7] & 0x1e00 && trim == row[11], "backup config/info trim mismatch");
        std::fs::write(out.join("stock.bin"), &stock).expect("write stock backup");
        let stock_hash = Sha256::digest(&stock);
        let eeprom_hash = Sha256::digest(&ee);
        std::fs::write(out.join("baseline.rs"), format!("pub const RECEIVER_CONFIG: [u16; 8] = {config:?};\npub const INFO_ROW: [u16; 16] = {row:?};\npub const EEPROM_SOURCE: [u8; 128] = {ee:?};\npub const EEPROM_HASH: [u8; 32] = {eeprom_hash:?};\npub const ROM_HASH: [u8; 32] = {stock_hash:?};\npub const BASELINE_EXTERNAL: bool = {};\n", backup.is_some())).expect("write baseline");
        let from = from.map(|v| format!("Some({v:?})")).unwrap_or_else(|| "None".into());
        std::fs::write(out.join("selected-hash.rs"), format!("pub const SELECTED_HASH: [u8; 32] = {parsed:?};\npub const FROM_HASH: Option<[u8; 32]> = {from};\npub const FIRMWARE_HASH: [u8; 32] = {firmware_hash:?};")).expect("write selected hash");
    }
}
