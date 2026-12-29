pub const KEY: u32 = 0x0906_050f;
pub const IDS: [u16; 2] = [0x3f1a, 0x3f25];
pub const EXPECTED_CONFIG: [u16; 8] = [0x1000, 0x2000, 0, 1, 2, 3, 4, 0x50];
#[cfg(not(feature = "selected-writer"))]
pub const RECEIVER_CONFIG: [u16; 8] = [0x1000, 0x2000, 0x0000, 0x0001, 0x0002, 0x0003, 0x0004, 0x0052];
pub const EEPROM_KEY: u32 = 0x090f_0506;
pub const EEPROM_BYTES: usize = 128;
#[cfg(not(feature = "selected-writer"))]
pub const INFO_ROW: [u16; 16] = [0,0,0,0,0,0,0,0,0x0fa0,0,0x0019,0,0,0x00aa,4,1];

#[cfg(not(feature = "selected-writer"))]
const fn eeprom_source() -> [u8; 128] { [0xff; 128] }
#[cfg(not(feature = "selected-writer"))]
pub const EEPROM_SOURCE: [u8; 128] = eeprom_source();
#[cfg(not(feature = "selected-writer"))]
pub const EEPROM_HASH: [u8; 32] = [0xe9, 0x17, 0x5d, 0xb6, 0x5a, 0x97, 0x89, 0x09, 0x6c, 0xa9, 0xcb, 0x55, 0x24, 0xd3, 0xab, 0xc2, 0x10, 0x7d, 0xf0, 0x3e, 0x3c, 0x9b, 0xa3, 0xaf, 0x1a, 0xca, 0x62, 0x8f, 0x9c, 0x5d, 0x3b, 0xd2];
#[cfg(not(feature = "selected-writer"))]
pub const ROM_HASH: [u8; 32] = [0; 32];
#[cfg(not(feature = "selected-writer"))]
pub const BASELINE_EXTERNAL: bool = false;
#[cfg(feature = "selected-writer")]
include!(concat!(env!("OUT_DIR"), "/baseline.rs"));

#[cfg(feature = "selected-writer")]
include!(concat!(env!("OUT_DIR"), "/selected-hash.rs"));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArmCommand {
    Write,
    Recover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashArmCommand {
    Finish,
    Selected,
}

pub struct FlashArmParser {
    finish: usize,
    selected: usize,
}
impl FlashArmParser {
    pub fn new() -> Self {
        Self { finish: 0, selected: 0 }
    }
    pub fn feed(&mut self, b: u8) -> Option<FlashArmCommand> {
        const FINISH: &[u8] = b"ARM-FLASH-FINISH";
        const SELECTED: &[u8] = b"ARM-SELECTED-ROM";
        fn next(pos: usize, b: u8, token: &[u8]) -> usize {
            if b == token[pos] { pos + 1 } else { usize::from(b == token[0]) }
        }
        self.finish = next(self.finish, b, FINISH);
        self.selected = next(self.selected, b, SELECTED);
        if self.finish == FINISH.len() {
            *self = Self::new();
            Some(FlashArmCommand::Finish)
        } else if self.selected == SELECTED.len() {
            *self = Self::new();
            Some(FlashArmCommand::Selected)
        } else {
            None
        }
    }
}

pub struct ArmParser {
    write: usize,
    recover: usize,
}

impl ArmParser {
    pub fn new() -> Self {
        Self {
            write: 0,
            recover: 0,
        }
    }
    pub fn feed(&mut self, b: u8) -> Option<ArmCommand> {
        const WRITE: &[u8] = b"ARM-EEPROM-WRITE";
        const RECOVER: &[u8] = b"ARM-EEPROM-RECOVER";
        fn next(pos: usize, b: u8, token: &[u8]) -> usize {
            if b == token[pos] {
                pos + 1
            } else {
                usize::from(b == token[0])
            }
        }
        self.write = next(self.write, b, WRITE);
        self.recover = next(self.recover, b, RECOVER);
        if self.write == WRITE.len() {
            self.write = 0;
            self.recover = 0;
            Some(ArmCommand::Write)
        } else if self.recover == RECOVER.len() {
            self.write = 0;
            self.recover = 0;
            Some(ArmCommand::Recover)
        } else {
            None
        }
    }
}

pub fn sha256_128(data: &[u8; 128]) -> [u8; 32] {
    sha256(data)
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h = [
        0x6a09e667u32,
        0xbb67ae85,
        0x3c6ef372,
        0xa54ff53a,
        0x510e527f,
        0x9b05688c,
        0x1f83d9ab,
        0x5be0cd19,
    ];
    let chunks = data.chunks_exact(64);
    let tail = chunks.remainder();
    let mut message = [0u8; 128];
    message[..tail.len()].copy_from_slice(tail);
    message[tail.len()] = 0x80;
    let n = if tail.len() < 56 { 64 } else { 128 };
    message[n - 8..n].copy_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in chunks.chain(message[..n].chunks_exact(64)) {
        let mut w = [0u32; 64];
        for (i, b) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (v, x) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *v = v.wrapping_add(x);
        }
    }
    let mut out = [0; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

pub fn adc_mv(raw: u16) -> u16 {
    if raw > 4095 {
        return u16::MAX;
    }
    ((u32::from(raw) * 3300) / 4096) as u16
}

pub fn rail_on(mv: u16) -> bool {
    (3000..=3600).contains(&mv)
}

pub fn rebound_fault(peak: u16, final_mv: u16, at80: u16) -> bool {
    peak > 300 || final_mv > at80.saturating_add(10)
}

pub fn process_power_cycle(index: usize, stage: usize) -> bool {
    index < 20 || stage == 2
}

pub fn eeprom_parameter(cfg: &[u16; 8]) -> u16 {
    (!(cfg[2] & 0x1e00)) & 0x3fff
}

pub fn bit(value: u32, width: u8, index: u8) -> bool {
    assert!(index < width);
    (value >> (width - 1 - index)) & 1 == 1
}

pub fn collect(previous: u16, level: bool) -> u16 {
    (previous << 1) | u16::from(level)
}

pub fn known(id: u16) -> bool {
    IDS.contains(&id)
}

pub fn configuration_readable(cfg: &[u16; 8]) -> bool {
    cfg.iter().all(|&word| word <= 0x3fff)
        && cfg.iter().any(|&word| word != 0)
        && cfg.iter().any(|&word| word != 0x3fff)
}

pub fn locked(cfg: &[u16; 8]) -> bool {
    // The reader's configuration field is word 7, bit 1. Ambiguous data
    // is never classified as unlocked; configuration_readable must pass first.
    cfg[7] & 2 != 0
}

pub fn matches_baseline(cfg: &[u16; 8]) -> bool {
    *cfg == EXPECTED_CONFIG
}

pub fn matches_receiver(cfg: &[u16; 8]) -> bool {
    *cfg == RECEIVER_CONFIG
}

pub fn stable_configuration(cfg: &[u16; 8]) -> bool {
    cfg[..5] == EXPECTED_CONFIG[..5] && configuration_readable(cfg) && !locked(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_most_significant_bit_first() {
        let mut rebuilt = 0u32;
        for i in 0..32 {
            rebuilt = (rebuilt << 1) | u32::from(bit(KEY, 32, i));
        }
        assert_eq!(rebuilt, 0x0906050f);
        assert!(!bit(KEY, 32, 0));
        assert!(bit(KEY, 32, 31));
        assert!(bit(0x03, 8, 6));
        assert!(bit(0x03, 8, 7));
        assert!(bit(0x09, 8, 4));
    }

    #[test]
    fn only_known_family_ids_are_accepted() {
        for known_id in IDS {
            let mut v = 0;
            for i in 0..14 {
                v = collect(v, bit(u32::from(known_id), 14, i));
            }
            assert_eq!(v, known_id);
            assert!(known(v));
        }
        assert!(!known(0));
        assert!(!known(0x3fff));
    }

    #[test]
    fn protection_and_blank_config_are_not_confused() {
        let mut cfg = [
            0x1555, 0x1111, 0x2222, 0x1111, 0x1111, 0x2222, 0x3333, 0x0200,
        ];
        assert!(configuration_readable(&cfg));
        assert!(!locked(&cfg));
        cfg[7] |= 2;
        assert!(locked(&cfg));
        assert!(!configuration_readable(&[0; 8]));
        assert!(!configuration_readable(&[0x3fff; 8]));
        assert!(!configuration_readable(&[0x4000; 8]));
    }

    #[test]
    fn only_exact_baseline_config_is_accepted_for_the_direct_dump() {
        assert!(matches_baseline(&EXPECTED_CONFIG));
        let mut bad = EXPECTED_CONFIG;
        bad[7] = 0x0ff9;
        assert!(!matches_baseline(&bad));
    }

    #[test]
    fn stable_configuration_requires_known_prefix_and_clear_protection() {
        let mut bad = EXPECTED_CONFIG;
        bad[7] = 0x51;
        bad[7] &= !2;
        assert!(stable_configuration(&bad));
        assert!(!matches_baseline(&bad));
        bad[7] = 0x53;
        assert!(!stable_configuration(&bad));
        bad = [0x180a; 8];
        assert!(!stable_configuration(&bad));
    }

    #[test]
    fn receiver_config_is_distinct_and_does_not_require_the_remote_flag() {
        assert!(matches_receiver(&RECEIVER_CONFIG));
        assert!(!matches_baseline(&RECEIVER_CONFIG));
        assert!(configuration_readable(&RECEIVER_CONFIG));
        assert!(locked(&RECEIVER_CONFIG));
        let mut bad = RECEIVER_CONFIG;
        bad[7] = 0x0a51;
        assert!(!matches_receiver(&bad));
    }

    #[test]
    fn eeprom_parameter_is_the_complement_of_the_receiver_config_mask() {
        assert_eq!(eeprom_parameter(&RECEIVER_CONFIG), 0x3fff);
        assert_eq!(RECEIVER_CONFIG[2] & 0x1e00, RECEIVER_CONFIG[7] & 0x1e00);
        assert_eq!(EEPROM_KEY, 0x090f0506);
    }

    #[test]
    fn power_voltage_thresholds_and_info_row_are_explicit() {
        assert_eq!(adc_mv(0), 0);
        assert_eq!(adc_mv(4095), 3299);
        assert!(adc_mv(3724) >= 3000);
        assert!(adc_mv(620) < 500);
        assert_eq!(adc_mv(0xffff), u16::MAX);
        assert!(!rail_on(u16::MAX));
        assert!(rail_on(3000));
        assert!(!rail_on(2999));
        assert!(!rebound_fault(300, 120, 110));
        assert!(rebound_fault(301, 120, 110));
        assert!(rebound_fault(200, 125, 110));
        assert_eq!(INFO_ROW[11], RECEIVER_CONFIG[2] & 0x1e00);
    }

    #[test]
    fn twentieth_power_cycle_emits_its_discharge_before_full_rom() {
        assert!(process_power_cycle(19, 1));
        assert!(process_power_cycle(20, 2));
        assert!(!process_power_cycle(20, 0));
        assert!(!process_power_cycle(20, 3));
    }

    #[test]
    fn generic_sha256_matches_known_digest() {
        assert_eq!(
            sha256(b"abc"),
            [
                0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
                0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
                0xf2, 0x00, 0x15, 0xad,
            ]
        );
    }

    #[test]
    fn flash_arm_tokens_are_typed_and_distinct() {
        for token in [b"ARM-FLASH-WRITE".as_slice(), b"ARM-FLASH-INFO", b"ARM-FLASH-RECOVER"] {
            let mut p = FlashArmParser::new();
            for &b in token {
                assert_eq!(p.feed(b), None);
            }
        }
        let token = b"ARM-FLASH-FINISH";
        let mut p = FlashArmParser::new();
        for &b in &token[..token.len() - 1] {
            assert_eq!(p.feed(b), None);
        }
        assert_eq!(p.feed(token[token.len() - 1]), Some(FlashArmCommand::Finish));
    }

    #[test]
    fn eeprom_source_hash_is_checked_before_any_pulse() {
        assert_eq!(sha256_128(&EEPROM_SOURCE), EEPROM_HASH);
    }

    #[test]
    fn only_complete_typed_arm_tokens_select_real_writer_modes() {
        for b in b"AGSWY" {
            assert_eq!(ArmParser::new().feed(*b), None);
        }
        for (token, expected) in [
            (&b"ARM-EEPROM-WRITE"[..], ArmCommand::Write),
            (&b"ARM-EEPROM-RECOVER"[..], ArmCommand::Recover),
        ] {
            let mut parser = ArmParser::new();
            for &b in &token[..token.len() - 1] {
                assert_eq!(parser.feed(b), None);
            }
            assert_eq!(parser.feed(token[token.len() - 1]), Some(expected));
            let mut parser = ArmParser::new();
            let mut selected = None;
            for chunk in token.chunks(8) {
                for &b in chunk {
                    if let Some(command) = parser.feed(b) {
                        selected = Some(command);
                    }
                }
            }
            assert_eq!(selected, Some(expected));
        }
    }

    #[test]
    fn finishing_requires_only_the_complete_typed_finish_token() {
        for old in [b"ARM-FLASH-WRITE".as_slice(), b"ARM-FLASH-RECOVER", b"ARM-FLASH-INFO", b"F"] {
            let mut parser = FlashArmParser::new();
            for &b in old {
                assert_eq!(parser.feed(b), None);
            }
        }
        let token = b"ARM-FLASH-FINISH";
        for chunk in 1..=token.len() {
            let mut parser = FlashArmParser::new();
            let mut got = None;
            for part in token.chunks(chunk) {
                for &b in part {
                    if let Some(command) = parser.feed(b) {
                        assert!(got.is_none());
                        got = Some(command);
                    }
                }
            }
            assert_eq!(got, Some(FlashArmCommand::Finish));
            assert_eq!(parser.feed(b'X'), None);
            for &b in token {
                got = parser.feed(b);
            }
            assert_eq!(got, Some(FlashArmCommand::Finish));
        }
    }
}
