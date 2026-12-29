use crate::protocol::*;

pub const ID: u8 = 1;
pub const CONFIG: u8 = 2;
pub const INFO: u8 = 4;
pub const ROM: u8 = 8;
pub const EEPROM: u8 = 16;
pub const ALL: u8 = 31;
pub const ALLOW_CONFIG: u8 = 1;
pub const ALLOW_INFO: u8 = 2;
pub const ALLOW_ROM: u8 = 4;
pub const ALLOW_EEPROM: u8 = 8;
pub const ALLOW_ROM_WITH_CONFIG: u8 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Restore,
    EraseRom,
    ErasePage,
    EraseEeprom,
    InfoRecover,
    ConfigOnly,
    EepromWrite,
    EepromRecover,
}

impl Job {
    pub fn parse(s: &[u8]) -> Option<Self> {
        match s {
            b"ARM-RESTORE" => Some(Self::Restore),
            b"ARM-ERASE-ROM" => Some(Self::EraseRom),
            b"ARM-ERASE-PAGE" => Some(Self::ErasePage),
            b"ARM-ERASE-EEPROM" => Some(Self::EraseEeprom),
            b"ARM-INFO-RECOVER" => Some(Self::InfoRecover),
            b"ARM-CONFIG-ONLY" => Some(Self::ConfigOnly),
            b"ARM-EEPROM-WRITE" => Some(Self::EepromWrite),
            b"ARM-EEPROM-RECOVER" => Some(Self::EepromRecover),
            _ => None,
        }
    }
}

pub struct Image {
    pub id: u16,
    pub config: [u16; 8],
    pub info: [u16; 16],
    pub rom: [u16; ROM_WORDS],
    pub eeprom: [u8; EEPROM_BYTES],
}
impl Image {
    pub const fn new() -> Self {
        Self {
            id: 0,
            config: [0; 8],
            info: [0; 16],
            rom: [0; ROM_WORDS],
            eeprom: [0; EEPROM_BYTES],
        }
    }
}

pub struct State {
    pub baseline: Image,
    pub desired: Image,
    pub observed: Image,
    pub trim: Option<u16>,
    pub baseline_mask: u8,
    pub desired_mask: u8,
    pub flags: u8,
    pub baseline_hash: Option<[u8; 32]>,
    pub desired_hash: Option<[u8; 32]>,
    pub step: u8,
    pub page_erased: bool,
    pub upload_offsets: [usize; 10],
    pub scratch: [u16; ROM_WORDS],
}
impl State {
    pub const fn new() -> Self {
        Self {
            baseline: Image::new(),
            desired: Image::new(),
            observed: Image::new(),
            trim: None,
            baseline_mask: 0,
            desired_mask: 0,
            flags: 0,
            baseline_hash: None,
            desired_hash: None,
            step: 0,
            page_erased: false,
            upload_offsets: [0; 10],
            scratch: [0; ROM_WORDS],
        }
    }
    pub fn baseline_trim(&self) -> Option<u16> {
        if self.baseline_mask & CONFIG == 0 {
            return self.trim;
        }
        if blank_config(&self.baseline.config) {
            self.trim
        } else {
            trim(&self.baseline.config)
        }
    }
    pub fn desired_trim(&self) -> Result<u16, &'static str> {
        let config = if self.desired_mask & CONFIG != 0 {
            &self.desired.config
        } else {
            &self.baseline.config
        };
        if blank_config(config) && self.trim.is_some() {
            Ok(self.trim.unwrap())
        } else {
            trim(config).ok_or("STOP - desired config trim is invalid")
        }
    }
    pub fn reset(&mut self) {
        self.baseline.id = 0;
        self.desired.id = 0;
        self.observed.id = 0;
        self.baseline.config.fill(0);
        self.desired.config.fill(0);
        self.observed.config.fill(0);
        self.baseline.info.fill(0);
        self.desired.info.fill(0);
        self.observed.info.fill(0);
        self.baseline.rom.fill(0);
        self.desired.rom.fill(0);
        self.observed.rom.fill(0);
        self.scratch.fill(0);
        self.baseline.eeprom.fill(0);
        self.desired.eeprom.fill(0);
        self.observed.eeprom.fill(0);
        self.trim = None;
        self.baseline_mask = 0;
        self.desired_mask = 0;
        self.flags = 0;
        self.baseline_hash = None;
        self.desired_hash = None;
        self.step = 0;
        self.page_erased = false;
        self.upload_offsets.fill(0);
    }
}

pub trait Device {
    fn id(&mut self) -> Result<u16, &'static str>;
    fn config(&mut self) -> Result<[u16; 8], &'static str>;
    fn info(&mut self, trim: u16) -> Result<[u16; 16], &'static str>;
    fn rom(
        &mut self,
        trim: u16,
        ascending: bool,
        out: &mut [u16; ROM_WORDS],
    ) -> Result<(), &'static str>;
    fn eeprom(&mut self, trim: u16) -> Result<[u8; EEPROM_BYTES], &'static str>;
    fn erase_page(&mut self, trim: u16) -> Result<(), &'static str>;
    fn erase_rom(&mut self, trim: u16) -> Result<(), &'static str>;
    fn erase_eeprom(&mut self, trim: u16) -> Result<(), &'static str>;
    fn info_write(&mut self, trim: u16, info: &[u16; 16]) -> Result<(), &'static str>;
    fn config_write(&mut self, trim: u16, config: &[u16; 8]) -> Result<(), &'static str>;
    fn rom_write(
        &mut self,
        trim: u16,
        config: &[u16; 8],
        rom: &[u16; ROM_WORDS],
    ) -> Result<(), &'static str>;
    fn eeprom_write(&mut self, trim: u16, data: &[u8; EEPROM_BYTES]) -> Result<(), &'static str>;
}

fn target_trim(state: &State) -> Result<u16, &'static str> {
    state
        .baseline_trim()
        .ok_or("STOP - no valid trim; supply target backup config")
}

fn compare<T: PartialEq>(
    current: &T,
    baseline: &T,
    blank: bool,
    allow: bool,
    name: &'static str,
) -> Result<(), &'static str> {
    if current == baseline || (blank && allow) {
        Ok(())
    } else {
        Err(name)
    }
}

fn desired<'a>(state: &'a State, mask: u8) -> &'a Image {
    if state.desired_mask & mask != 0 {
        &state.desired
    } else {
        &state.baseline
    }
}

fn rom_hash(rom: &[u16; ROM_WORDS]) -> [u8; 32] {
    sha256_words(rom)
}

fn check_image(state: &State) -> Result<(), &'static str> {
    if state.baseline_mask != ALL {
        return Err("STOP - preflight requires complete baseline (ID/config/info/ROM/EEPROM)");
    }
    if state.baseline.id != TESTED_ID {
        return Err("STOP - writes supported only for tested ID 3F1A");
    }
    if state.flags & !31 != 0 {
        return Err("STOP - unsupported recovery flags");
    }
    let t = target_trim(state)?;
    if !valid_info(&state.baseline.info) {
        return Err("STOP - baseline info contains invalid data");
    }
    if state.baseline.info[11] != t
        && !(blank_info(&state.baseline.info) && state.flags & ALLOW_INFO != 0)
    {
        return Err("STOP - baseline info trim does not match config");
    }
    if !valid_rom(&state.baseline.rom) {
        return Err("STOP - baseline ROM contains invalid 14-bit words");
    }
    if state.baseline_hash != Some(rom_hash(&state.baseline.rom)) {
        return Err("STOP - baseline ROM hash missing or differs");
    }
    if state.desired_mask & ROM != 0 {
        if !valid_rom(&state.desired.rom) {
            return Err("STOP - desired ROM contains invalid 14-bit words");
        }
        if state.desired_hash != Some(rom_hash(&state.desired.rom)) {
            return Err("STOP - desired ROM hash missing or differs");
        }
    }
    if state.desired_mask & CONFIG != 0 {
        if blank_config(&state.desired.config) || trim(&state.desired.config) != Some(t) {
            return Err("STOP - desired config invalid or trim differs from target");
        }
    }
    if state.desired_mask & INFO != 0 {
        if !valid_info(&state.desired.info)
            || blank_info(&state.desired.info)
            || state.desired.info[11] != t
        {
            return Err("STOP - desired info invalid or trim differs from target");
        }
    }
    if state.desired_mask & ID != 0 && state.desired.id != state.baseline.id {
        return Err("STOP - desired ID differs from target");
    }
    Ok(())
}

fn preflight(device: &mut impl Device, state: &mut State) -> Result<(), &'static str> {
    let id = device.id()?;
    if id != state.baseline.id {
        return Err("STOP - preflight ID mismatch");
    }
    let config = device.config()?;
    if !config.iter().all(|&w| w <= 0x3fff) {
        return Err("STOP - preflight config contains invalid data");
    }
    compare(
        &config,
        &state.baseline.config,
        blank_config(&config),
        state.flags & ALLOW_CONFIG != 0,
        "STOP - preflight config mismatch",
    )?;
    let t = target_trim(state)?;
    let info = device.info(t)?;
    if !valid_info(&info) {
        return Err("STOP - preflight info contains invalid data");
    }
    compare(
        &info,
        &state.baseline.info,
        blank_info(&info),
        state.flags & ALLOW_INFO != 0,
        "STOP - preflight info mismatch",
    )?;
    device.rom(t, false, &mut state.scratch)?;
    if !valid_rom(&state.scratch) {
        return Err("STOP - preflight ROM contains invalid 14-bit words");
    }
    compare(
        &state.scratch,
        &state.baseline.rom,
        blank_rom(&state.scratch),
        state.flags & ALLOW_ROM != 0,
        "STOP - preflight ROM mismatch",
    )?;
    let eeprom = device.eeprom(t)?;
    compare(
        &eeprom,
        &state.baseline.eeprom,
        blank_eeprom(&eeprom),
        state.flags & ALLOW_EEPROM != 0,
        "STOP - preflight EEPROM mismatch",
    )?;
    state.observed.id = id;
    state.observed.config = config;
    state.observed.info = info;
    state.observed.rom.copy_from_slice(&state.scratch);
    state.observed.eeprom = eeprom;
    state.step = 1;
    Ok(())
}

fn verify(device: &mut impl Device, state: &mut State) -> Result<(), &'static str> {
    let t = state.desired_trim()?;
    if device.id()? != state.baseline.id {
        return Err("STOP - verify ID mismatch");
    }
    if device.config()? != desired(state, CONFIG).config {
        return Err("STOP - verify config mismatch");
    }
    if device.info(t)? != desired(state, INFO).info {
        return Err("STOP - verify info mismatch");
    }
    device.rom(t, true, &mut state.scratch)?;
    if state.scratch != desired(state, ROM).rom {
        return Err("STOP - verify ROM mismatch");
    }
    if device.eeprom(t)? != desired(state, EEPROM).eeprom {
        return Err("STOP - verify EEPROM mismatch");
    }
    state.step = 5;
    Ok(())
}

fn restore_info(device: &mut impl Device, state: &mut State) -> Result<(), &'static str> {
    let t = state.desired_trim()?;
    let info = desired(state, INFO).info;
    device.info_write(t, &info)?;
    device.info_write(t, &info)?;
    if device.info(t)? != info {
        return Err("STOP - info recovery verify mismatch");
    }
    Ok(())
}

fn erase_rom(device: &mut impl Device, state: &mut State) -> Result<(), &'static str> {
    let t = target_trim(state)?;
    if blank_info(&state.baseline.info) {
        return Err("STOP - ROM erase requires intact baseline info");
    }
    let cfg = device.config()?;
    if !blank_config(&cfg) && state.flags & ALLOW_ROM_WITH_CONFIG == 0 {
        return Err("STOP - ROM erase with config present untested; explicit flag required");
    }
    if blank_config(&cfg) && state.flags & ALLOW_CONFIG == 0 && !state.page_erased {
        return Err("STOP - current config blank; explicit recovery flag required");
    }
    let row = device.info(t)?;
    if row != state.baseline.info {
        return Err("STOP - ROM erase requires intact baseline info");
    }
    device.erase_rom(t)?;
    state.step = 2;
    device.rom(t, false, &mut state.scratch)?;
    if !blank_rom(&state.scratch) {
        return Err("STOP - ROM erase did not return zero");
    }
    if device.info(t)? != row {
        return Err("STOP - ROM erase changed info row");
    }
    state.step = 3;
    Ok(())
}

fn page_erase(device: &mut impl Device, state: &mut State) -> Result<(), &'static str> {
    let t = target_trim(state)?;
    if device.info(t)? != state.baseline.info {
        return Err("STOP - page erase requires intact baseline info");
    }
    device.erase_page(t)?;
    if !blank_config(&device.config()?) {
        return Err("STOP - page erase did not blank config");
    }
    if !blank_info(&device.info(t)?) {
        return Err("STOP - page erase did not blank info");
    }
    state.page_erased = true;
    Ok(())
}

fn eeprom_erase(device: &mut impl Device, state: &mut State) -> Result<(), &'static str> {
    let t = target_trim(state)?;
    let cfg = device.config()?;
    if !blank_config(&cfg) && cfg != state.baseline.config {
        return Err("STOP - EEPROM erase config mismatch");
    }
    if blank_config(&cfg) && state.flags & ALLOW_CONFIG == 0 && !state.page_erased {
        return Err("STOP - current config blank; explicit recovery flag required");
    }
    device.erase_eeprom(t)?;
    if !blank_eeprom(&device.eeprom(t)?) {
        return Err("STOP - EEPROM erase did not return FF");
    }
    Ok(())
}

pub fn run(device: &mut impl Device, state: &mut State, job: Job) -> Result<(), &'static str> {
    state.step = 0;
    state.page_erased = false;
    check_image(state)?;
    preflight(device, state)?;
    let t = target_trim(state)?;
    match job {
        Job::Restore => {
            let cfg = desired(state, CONFIG).config;
            let info = desired(state, INFO).info;
            let eeprom = desired(state, EEPROM).eeprom;
            if blank_config(&cfg) || blank_info(&info) {
                return Err("STOP - restore needs valid desired config and info");
            }
            if state.observed.config != cfg || state.observed.info != info {
                if !blank_config(&state.observed.config) && !blank_info(&state.observed.info) {
                    page_erase(device, state)?;
                }
                if blank_config(&state.observed.config)
                    && !blank_info(&state.observed.info)
                    && state.observed.info == info
                {
                    // The observed stock recovery path can have intact info with blank config.
                } else if device.info(t)? != info
                    && (blank_config(&state.observed.config) || blank_rom(&state.observed.rom))
                {
                    restore_info(device, state)?;
                }
            }
            if state.observed.rom != desired(state, ROM).rom || !blank_rom(&state.observed.rom) {
                if !blank_config(&device.config()?)
                    && state.flags & ALLOW_ROM_WITH_CONFIG == 0
                    && state.observed.config == cfg
                {
                    // Normal restore deliberately uses the tested config-blank path.
                    page_erase(device, state)?;
                    restore_info(device, state)?;
                }
                if !blank_rom(&state.observed.rom) {
                    erase_rom(device, state)?;
                }
            }
            device.rom_write(t, &cfg, &desired(state, ROM).rom)?;
            state.step = 4;
            if state.observed.eeprom != eeprom {
                if !blank_eeprom(&state.observed.eeprom) {
                    eeprom_erase(device, state)?;
                }
                device.eeprom_write(t, &eeprom)?;
            }
            verify(device, state)?;
        }
        Job::EraseRom => {
            erase_rom(device, state)?;
        }
        Job::ErasePage => {
            page_erase(device, state)?;
        }
        Job::EraseEeprom => {
            eeprom_erase(device, state)?;
        }
        Job::InfoRecover => {
            if blank_info(&desired(state, INFO).info) {
                return Err("STOP - info recovery needs nonblank desired info");
            }
            if state.observed.info != desired(state, INFO).info && !blank_info(&state.observed.info)
            {
                return Err("STOP - info recovery requires blank info or explicit restore");
            }
            restore_info(device, state)?;
        }
        Job::ConfigOnly => {
            if !blank_config(&state.observed.config) {
                return Err("STOP - config-only requires blank config");
            }
            let cfg = desired(state, CONFIG).config;
            if blank_config(&cfg) {
                return Err("STOP - config-only needs nonblank desired config");
            }
            device.config_write(t, &cfg)?;
            if device.config()? != cfg {
                return Err("STOP - config-only verify mismatch");
            }
        }
        Job::EepromWrite => {
            eeprom_erase(device, state)?;
            device.eeprom_write(t, &desired(state, EEPROM).eeprom)?;
            if device.eeprom(t)? != desired(state, EEPROM).eeprom {
                return Err("STOP - EEPROM verify mismatch");
            }
        }
        Job::EepromRecover => {
            let desired = desired(state, EEPROM).eeprom;
            if !state
                .observed
                .eeprom
                .iter()
                .zip(desired)
                .all(|(&a, b)| a & b == b)
            {
                return Err("STOP - EEPROM recovery needs erase for 0-to-1 bits");
            }
            device.eeprom_write(t, &desired)?;
            if device.eeprom(t)? != desired {
                return Err("STOP - EEPROM recovery verify mismatch");
            }
        }
    }
    Ok(())
}

pub fn region(key: &[u8]) -> Option<(bool, u8)> {
    let (base, rest) = if let Some(s) = key.strip_prefix(b"BASE-") {
        (true, s)
    } else if let Some(s) = key.strip_prefix(b"NEW-") {
        (false, s)
    } else {
        return None;
    };
    let mask = match rest {
        b"ID" => ID,
        b"CONFIG" => CONFIG,
        b"INFO" => INFO,
        b"ROM" => ROM,
        b"EEPROM" => EEPROM,
        _ => return None,
    };
    Some((base, mask))
}

pub fn size(mask: u8) -> usize {
    match mask {
        ID => 2,
        CONFIG => 16,
        INFO => 32,
        ROM => 4096,
        EEPROM => 128,
        _ => 0,
    }
}

pub fn set(state: &mut State, key: &[u8], offset: usize, raw: &[u8]) -> Result<(), &'static str> {
    let (base, mask) = region(key).ok_or("STOP - unknown upload key")?;
    let length = size(mask);
    let index = mask.trailing_zeros() as usize + if base { 0 } else { 5 };
    if offset > length
        || raw.len() > length - offset
        || (mask != EEPROM && (offset % 2 != 0 || raw.len() % 2 != 0))
    {
        return Err("STOP - upload range");
    }
    if offset == 0 {
        if base {
            state.baseline_mask &= !mask;
            if mask == ROM {
                state.baseline_hash = None;
            }
        } else {
            state.desired_mask &= !mask;
            if mask == ROM {
                state.desired_hash = None;
            }
        }
    }
    if offset != state.upload_offsets[index] {
        return Err("STOP - upload offset not contiguous");
    }
    let image = if base {
        &mut state.baseline
    } else {
        &mut state.desired
    };
    if mask == EEPROM {
        image.eeprom[offset..offset + raw.len()].copy_from_slice(raw);
    } else {
        let words: &mut [u16] = match mask {
            ID => core::slice::from_mut(&mut image.id),
            CONFIG => &mut image.config,
            INFO => &mut image.info,
            ROM => &mut image.rom,
            _ => &mut [],
        };
        for (i, b) in raw.chunks_exact(2).enumerate() {
            words[offset / 2 + i] = u16::from_le_bytes([b[0], b[1]]);
        }
    }
    state.upload_offsets[index] = offset + raw.len();
    if offset + raw.len() == length {
        if base {
            state.baseline_mask |= mask;
        } else {
            state.desired_mask |= mask;
        }
        state.upload_offsets[index] = 0;
    }
    Ok(())
}

pub fn get(state: &State, mask: u8, offset: usize, out: &mut [u8]) -> usize {
    let image = &state.observed;
    let len = size(mask).saturating_sub(offset).min(out.len());
    if mask == EEPROM {
        out[..len].copy_from_slice(&image.eeprom[offset..offset + len]);
    } else {
        let words: &[u16] = match mask {
            ID => core::slice::from_ref(&image.id),
            CONFIG => &image.config,
            INFO => &image.info,
            ROM => &image.rom,
            _ => &[],
        };
        for (i, b) in out[..len].iter_mut().enumerate() {
            let byte_offset = offset + i;
            *b = words[byte_offset / 2].to_le_bytes()[byte_offset % 2];
        }
    }
    len
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{vec, vec::Vec};
    fn image() -> Image {
        let mut i = Image::new();
        i.id = TESTED_ID;
        i.config = [1; 8];
        i.config[2] = 0x0400;
        i.config[7] = 0x0400;
        i.info[11] = 0x0400;
        i.rom[0] = 0x1234;
        i.eeprom = [0xff; 128];
        i
    }
    fn state() -> State {
        let mut s = State::new();
        s.baseline = image();
        s.baseline_mask = ALL;
        s.baseline_hash = Some(rom_hash(&s.baseline.rom));
        s
    }
    #[test]
    fn typed_arm_is_exact_and_unknown_commands_are_not_armed() {
        assert_eq!(Job::parse(b"ARM-RESTORE"), Some(Job::Restore));
        assert_eq!(Job::parse(b"xARM-RESTORE"), None);
        assert_eq!(Job::parse(b"ARM-RESTORE!"), None);
        assert_eq!(Job::parse(b"R"), None);
    }
    #[test]
    fn baseline_hash_and_trim_are_required() {
        let mut s = state();
        assert!(check_image(&s).is_ok());
        s.baseline_hash = None;
        assert!(check_image(&s).is_err());
        s = state();
        s.baseline.info[11] = 0x0800;
        assert!(check_image(&s).is_err());
    }
    #[test]
    fn blank_recovery_is_explicit() {
        let x = [1, 2];
        let y = [0, 0];
        assert!(compare(&x, &x, false, false, "error").is_ok());
        assert!(compare(&y, &x, true, true, "error").is_ok());
        assert!(compare(&y, &x, true, false, "error").is_err());
    }
    struct Mock {
        image: Image,
        calls: Vec<&'static str>,
        fail: bool,
    }
    impl Mock {
        fn new() -> Self {
            Self {
                image: image(),
                calls: vec![],
                fail: false,
            }
        }
    }
    impl Device for Mock {
        fn id(&mut self) -> Result<u16, &'static str> {
            self.calls.push("id");
            Ok(self.image.id)
        }
        fn config(&mut self) -> Result<[u16; 8], &'static str> {
            self.calls.push("config");
            Ok(self.image.config)
        }
        fn info(&mut self, _: u16) -> Result<[u16; 16], &'static str> {
            self.calls.push("info");
            Ok(self.image.info)
        }
        fn rom(&mut self, _: u16, _: bool, out: &mut [u16; ROM_WORDS]) -> Result<(), &'static str> {
            self.calls.push("rom");
            out.copy_from_slice(&self.image.rom);
            Ok(())
        }
        fn eeprom(&mut self, _: u16) -> Result<[u8; EEPROM_BYTES], &'static str> {
            self.calls.push("eeprom");
            Ok(self.image.eeprom)
        }
        fn erase_page(&mut self, _: u16) -> Result<(), &'static str> {
            self.calls.push("erase-page");
            if self.fail {
                return Err("STOP - synthetic");
            }
            self.image.config = [0; 8];
            self.image.info = [0; 16];
            Ok(())
        }
        fn erase_rom(&mut self, _: u16) -> Result<(), &'static str> {
            self.calls.push("erase-rom");
            self.image.rom = [0; ROM_WORDS];
            Ok(())
        }
        fn erase_eeprom(&mut self, _: u16) -> Result<(), &'static str> {
            self.calls.push("erase-eeprom");
            self.image.eeprom = [0xff; EEPROM_BYTES];
            Ok(())
        }
        fn info_write(&mut self, _: u16, info: &[u16; 16]) -> Result<(), &'static str> {
            self.calls.push("write-info");
            self.image.info = *info;
            Ok(())
        }
        fn config_write(&mut self, _: u16, config: &[u16; 8]) -> Result<(), &'static str> {
            self.calls.push("write-config");
            self.image.config = *config;
            Ok(())
        }
        fn rom_write(
            &mut self,
            _: u16,
            config: &[u16; 8],
            rom: &[u16; ROM_WORDS],
        ) -> Result<(), &'static str> {
            self.calls.push("write-rom");
            self.image.config = *config;
            self.image.rom.copy_from_slice(rom);
            Ok(())
        }
        fn eeprom_write(&mut self, _: u16, data: &[u8; EEPROM_BYTES]) -> Result<(), &'static str> {
            self.calls.push("write-eeprom");
            self.image.eeprom = *data;
            Ok(())
        }
    }
    #[test]
    fn restore_preflights_and_uses_tested_config_blank_path() {
        let mut s = state();
        let mut d = Mock::new();
        run(&mut d, &mut s, Job::Restore).unwrap();
        assert_eq!(&d.calls[..5], ["id", "config", "info", "rom", "eeprom"]);
        assert!(
            d.calls.iter().position(|&x| x == "erase-page").unwrap()
                < d.calls.iter().position(|&x| x == "erase-rom").unwrap()
        );
        assert_eq!(d.calls.iter().filter(|&&x| x == "write-info").count(), 2);
        assert_eq!(d.calls.iter().filter(|&&x| x == "erase-eeprom").count(), 0);
        assert_eq!(s.step, 5);
    }
    #[test]
    fn failed_preflight_or_pulse_never_retries() {
        let mut s = state();
        let mut d = Mock::new();
        d.image.eeprom[0] = 0;
        assert!(run(&mut d, &mut s, Job::Restore).is_err());
        assert!(!d
            .calls
            .iter()
            .any(|x| x.starts_with("erase") || x.starts_with("write")));
        let mut d = Mock::new();
        d.fail = true;
        assert!(run(&mut d, &mut s, Job::Restore).is_err());
        assert_eq!(d.calls.iter().filter(|&&x| x == "erase-page").count(), 1);
    }
    #[test]
    fn upload_is_contiguous_and_little_endian() {
        let mut s = state();
        set(&mut s, b"BASE-ID", 0, &[0x34, 0x12]).unwrap();
        assert_eq!(s.baseline.id, 0x1234);
        assert!(set(&mut s, b"NEW-ROM", 2, &[1, 0]).is_err());
        set(&mut s, b"NEW-ROM", 0, &[0x34, 0x12]).unwrap();
        assert_eq!(s.desired.rom[0], 0x1234);
        assert_eq!(s.desired_mask & ROM, 0);
    }
}
