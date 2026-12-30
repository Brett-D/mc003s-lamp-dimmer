const DEBOUNCE_MS: u64 = 30;
const HOLD_MS: u64 = 500;
const STEP_MS: u64 = 40;
const DOUBLE_MS: u64 = 300;
const PRESET_MS: u64 = 3_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    WaitRelease,
    Idle,
    Press,
    Ramp,
}

#[derive(Clone, Debug)]
pub struct UiTime {
    pub level: u8,
    pub remembered: u8,
    pub faulted: bool,
    phase: Phase,
    brighter: bool,
    raw: bool,
    now: u64,
    contact: Option<u64>,
    release: Option<u64>,
    hold: Option<u64>,
    step: Option<u64>,
    pending: Option<u64>,
    candidate: bool,
    preset: Option<u64>,
}

impl Default for UiTime {
    fn default() -> Self {
        Self {
            level: 0,
            remembered: 40,
            faulted: false,
            phase: Phase::WaitRelease,
            brighter: true,
            raw: false,
            now: 0,
            contact: None,
            release: Some(0),
            hold: None,
            step: None,
            pending: None,
            candidate: false,
            preset: None,
        }
    }
}

impl UiTime {
    fn request(&mut self, level: u8) {
        self.level = level;
        if level != 0 {
            self.remembered = level;
        }
    }

    fn resolve_tap(&mut self) {
        if self.pending.is_some() {
            self.pending = None;
            self.candidate = false;
            let level = if self.level == 0 { self.remembered } else { 0 };
            self.request(level);
        }
    }

    fn expire_pending(&mut self, now: u64, touched: bool) {
        if self.pending.is_some_and(|at| now > at || (now == at && !touched))
            && !self.candidate
            && self.phase == Phase::Idle
        {
            self.resolve_tap();
        }
    }

    fn released_tap(&mut self, at: u64) {
        if self.preset.is_some() {
            let next = match self.level {
                40 => 60,
                60 => 90,
                _ => 40,
            };
            self.request(next);
        } else if self.pending.is_some() {
            self.pending = None;
            self.candidate = false;
            self.request(40);
        } else {
            self.pending = Some(at + DOUBLE_MS);
            return;
        }
        self.preset = Some(at + PRESET_MS);
    }

    fn ramp_step(&mut self) {
        if self.brighter && self.level < 90 {
            self.request(self.level + 1);
        } else if !self.brighter && self.level > 10 {
            self.request(self.level - 1);
        }
    }

    fn start_hold(&mut self, at: u64) {
        self.phase = Phase::Ramp;
        self.pending = None;
        self.candidate = false;
        self.preset = None;
        if self.level == 0 {
            self.brighter = true;
            self.request(10);
        } else {
            if self.level == 90 {
                self.brighter = false;
            } else if self.level <= 10 {
                self.brighter = true;
            }
            self.ramp_step();
        }
        self.step = Some(at + STEP_MS);
    }

    fn active_deadlines(&mut self, now: u64, inclusive: bool) {
        if self.phase == Phase::Press {
            if let Some(at) = self.hold.filter(|&at| if inclusive { now >= at } else { now > at }) {
                self.start_hold(at);
            }
        }
        if self.phase == Phase::Ramp {
            while let Some(at) = self.step.filter(|&at| if inclusive { now >= at } else { now > at }) {
                self.ramp_step();
                if (self.brighter && self.level == 90) || (!self.brighter && self.level == 10) {
                    self.step = None;
                } else {
                    self.step = Some(at + STEP_MS);
                }
            }
        }
    }

    fn contact_deadline(&mut self, now: u64, inclusive: bool) {
        if self.phase == Phase::Idle {
            if let Some(at) = self.contact.filter(|&at| {
                if inclusive { now >= at + DEBOUNCE_MS } else { now > at + DEBOUNCE_MS }
            }) {
                self.phase = Phase::Press;
                self.hold = Some(at + HOLD_MS);
            }
        }
    }

    fn release_deadline(&mut self, now: u64, inclusive: bool) {
        if let Some(at) = self.release.filter(|&at| {
            if inclusive { now >= at + DEBOUNCE_MS } else { now > at + DEBOUNCE_MS }
        }) {
            if self.phase == Phase::Press {
                self.released_tap(at + DEBOUNCE_MS);
            } else if self.phase == Phase::Ramp {
                self.brighter = !self.brighter;
            }
            self.phase = Phase::Idle;
            self.contact = None;
            self.release = None;
            self.hold = None;
            self.step = None;
            self.candidate = false;
        } else if self.phase == Phase::WaitRelease && self.release.is_none() {
            self.release = Some(now);
        }
    }

    pub fn advance(&mut self, now: u64, touched: bool) -> Result<bool, String> {
        if now < self.now {
            return Err("UI time must be monotonic".into());
        }
        let before = self.level;
        self.now = now;
        if self.faulted {
            return Ok(false);
        }
        if self.preset.is_some_and(|at| now >= at) {
            self.preset = None;
        }
        self.expire_pending(now, touched);
        if self.raw && !touched {
            self.contact_deadline(now, true);
            self.active_deadlines(now, false);
        }
        if !self.raw && touched {
            self.release_deadline(now, true);
            self.expire_pending(now, touched);
        }
        if touched != self.raw {
            self.raw = touched;
            if touched {
                self.release = None;
                if self.phase == Phase::Idle {
                    self.contact = Some(now);
                    self.candidate = self.pending.is_some_and(|at| now < at);
                }
            } else {
                if self.phase == Phase::Idle && self.contact.is_some() {
                    self.contact = None;
                    self.candidate = false;
                    if self.pending.is_some_and(|at| now >= at) {
                        self.resolve_tap();
                    }
                } else if matches!(self.phase, Phase::WaitRelease | Phase::Press | Phase::Ramp) {
                    self.release = Some(now);
                }
            }
        }
        if touched && self.phase == Phase::Idle {
            self.contact_deadline(now, true);
        }
        if !touched {
            self.release_deadline(now, true);
            self.expire_pending(now, touched);
        }
        if touched && self.phase == Phase::Press {
            self.active_deadlines(now, true);
        }
        if touched && self.phase == Phase::Ramp {
            self.active_deadlines(now, true);
        }
        Ok(self.level != before)
    }

    pub fn observe(&mut self, level: u8) -> bool {
        if self.faulted || level > 90 {
            return false;
        }
        self.request(level);
        self.pending = None;
        self.candidate = false;
        self.preset = None;
        if self.phase != Phase::Idle || self.contact.is_some() {
            self.phase = Phase::WaitRelease;
            self.contact = None;
            self.release = if self.raw { None } else { Some(self.now) };
            self.hold = None;
            self.step = None;
        }
        true
    }

    pub fn fault(&mut self) {
        self.request(0);
        self.faulted = true;
        self.pending = None;
        self.candidate = false;
        self.preset = None;
        self.phase = Phase::WaitRelease;
        self.contact = None;
        self.release = None;
        self.hold = None;
        self.step = None;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(ui: &mut UiTime, from: u64, to: u64, touched: bool, cadence: u64) {
        let mut at = from;
        ui.advance(at, touched).unwrap();
        while at < to {
            at = (at + cadence).min(to);
            ui.advance(at, touched).unwrap();
        }
    }

    fn lit(cadence: u64) -> (UiTime, u64) {
        let mut ui = UiTime::default();
        samples(&mut ui, 0, 30, false, cadence);
        samples(&mut ui, 30, 110, true, cadence);
        samples(&mut ui, 110, 470, false, cadence);
        assert_eq!(ui.level, 40);
        (ui, 470)
    }

    #[test]
    fn double_taps_do_not_blank_at_4ms_8ms_or_irregular_samples() {
        for cadence in [4, 8, 17] {
            for gap in [80, 120, 150, 200, 250] {
                let (mut ui, at) = lit(cadence);
                samples(&mut ui, at, at + 80, true, cadence);
                samples(&mut ui, at + 80, at + 80 + gap, false, cadence);
                assert_eq!(ui.level, 40, "gap {gap}, cadence {cadence}");
                samples(&mut ui, at + 80 + gap, at + 160 + gap, true, cadence);
                samples(&mut ui, at + 160 + gap, at + 200 + gap, false, cadence);
                assert_eq!(ui.level, 40);
                assert!(ui.preset.is_some(), "gap {gap}, cadence {cadence}");
            }
        }
    }

    #[test]
    fn hold_step_and_preset_use_elapsed_time_not_sample_count() {
        for cadence in [4, 8, 17] {
            let (mut ui, at) = lit(cadence);
            samples(&mut ui, at, at + 250, true, cadence);
            samples(&mut ui, at + 250, at + 600, false, cadence);
            assert_eq!(ui.level, 0);
            samples(&mut ui, at + 600, at + 680, true, cadence);
            samples(&mut ui, at + 680, at + 1_020, false, cadence);
            assert_eq!(ui.level, 40, "cadence {cadence}, phase {:?}, pending {:?}, now {}", ui.phase, ui.pending, ui.now);
            let start = at + 1_020;
            samples(&mut ui, start, start + 499, true, cadence);
            assert_eq!(ui.level, 40);
            samples(&mut ui, start + 499, start + 500, true, cadence);
            assert_eq!(ui.level, 41);
            samples(&mut ui, start + 500, start + 540, true, cadence);
            assert_eq!(ui.level, 42);
        }
        let mut ui = UiTime::default();
        ui.advance(30, false).unwrap();
        ui.advance(40, true).unwrap();
        ui.advance(100, false).unwrap();
        ui.advance(140, true).unwrap();
        ui.advance(200, false).unwrap();
        ui.advance(230, false).unwrap();
        assert_eq!(ui.level, 40);
        assert!(ui.preset.is_some());
        ui.advance(3_229, false).unwrap();
        assert!(ui.preset.is_some());
        ui.advance(3_230, false).unwrap();
        assert!(ui.preset.is_none());
    }

    #[test]
    fn contacts_through_450ms_toggle_and_550ms_holds() {
        for cadence in [4, 8, 17] {
            let (mut ui, at) = lit(cadence);
            samples(&mut ui, at, at + 450, true, cadence);
            samples(&mut ui, at + 450, at + 850, false, cadence);
            assert_eq!(ui.level, 0);
            let (mut ui, at) = lit(cadence);
            samples(&mut ui, at, at + 550, true, cadence);
            samples(&mut ui, at + 550, at + 600, false, cadence);
            assert_eq!(ui.level, 42);
        }
    }

    #[test]
    fn sparse_calls_process_deadlines_and_reject_time_regression() {
        let mut ui = UiTime::default();
        ui.advance(30, false).unwrap();
        ui.advance(40, true).unwrap();
        ui.advance(1_000, true).unwrap();
        assert_eq!(ui.level, 21);
        assert!(ui.advance(999, true).is_err());
        ui.advance(1_030, false).unwrap();
        assert_eq!(ui.level, 22);
        ui.fault();
        ui.advance(2_000, true).unwrap();
        assert!(!ui.observe(40));
        ui.reset();
        assert!(!ui.faulted);
    }

    #[test]
    fn sparse_single_tap_expires_after_overdue_debounced_release() {
        for fourth in [false, true] {
            let mut ui = UiTime::default();
            ui.advance(30, false).unwrap();
            ui.advance(40, true).unwrap();
            ui.advance(100, false).unwrap();
            assert_eq!(ui.level, 0);
            assert!(ui.advance(500, fourth).unwrap());
            assert_eq!(ui.level, 40);
            assert!(ui.pending.is_none());
            assert!(ui.preset.is_none());
            if fourth {
                assert_eq!(ui.contact, Some(500));
                assert!(!ui.candidate);
            }
        }
        let mut ui = UiTime::default();
        ui.advance(30, false).unwrap();
        ui.advance(40, true).unwrap();
        ui.advance(100, false).unwrap();
        ui.advance(429, false).unwrap();
        assert_eq!(ui.level, 0);
        assert!(ui.advance(430, false).unwrap());
        assert_eq!(ui.level, 40);
    }
}

fn sample(ui: &mut UiTime, from: u64, to: u64, touched: bool, cadence: u64) -> Result<(), String> {
    let mut at = from;
    ui.advance(at, touched)?;
    while at < to {
        at = (at + cadence).min(to);
        ui.advance(at, touched)?;
    }
    Ok(())
}

pub fn check() -> Result<(), String> {
    println!("HOST UI TIME MODEL ONLY: explicit elapsed milliseconds; no target clock integration");
    println!("Acceptance: 500 ms hold, 40 ms steps, 300 ms double-tap window, 3000 ms presets");
    for cadence in [4, 8, 17] {
        let mut ui = UiTime::default();
        sample(&mut ui, 0, 30, false, cadence)?;
        sample(&mut ui, 30, 110, true, cadence)?;
        sample(&mut ui, 110, 470, false, cadence)?;
        if ui.level != 40 {
            return Err(format!("tap failed at {cadence} ms cadence"));
        }
        sample(&mut ui, 470, 550, true, cadence)?;
        sample(&mut ui, 550, 750, false, cadence)?;
        if ui.level != 40 {
            return Err(format!("200 ms gap blanked at {cadence} ms cadence"));
        }
        sample(&mut ui, 750, 830, true, cadence)?;
        sample(&mut ui, 830, 870, false, cadence)?;
        if ui.level != 40 || ui.preset.is_none() {
            return Err(format!("200 ms double tap failed at {cadence} ms cadence"));
        }
        let mut ui = UiTime::default();
        sample(&mut ui, 0, 30, false, cadence)?;
        sample(&mut ui, 30, 110, true, cadence)?;
        sample(&mut ui, 110, 470, false, cadence)?;
        sample(&mut ui, 470, 720, true, cadence)?;
        sample(&mut ui, 720, 1_100, false, cadence)?;
        if ui.level != 0 {
            return Err(format!("250 ms contact failed to toggle at {cadence} ms cadence"));
        }
    }
    let mut ui = UiTime::default();
    ui.advance(30, false)?;
    if !ui.observe(60) {
        return Err("external observation was rejected".into());
    }
    ui.fault();
    if ui.observe(40) {
        return Err("faulted model accepted external observation".into());
    }
    ui.reset();
    if ui.faulted || ui.level != 0 {
        return Err("reset did not clear UI fault state".into());
    }
    println!("Host model passed at 4 ms, 8 ms and irregular 17 ms sampling");
    Ok(())
}
