use crate::experiment::{Case, END, Inputs, ROOTS, Record, START, Sample};
use mc_simulation::FixedStep;
use mc_view::KeyCode;
use std::{fmt::Write, time::Duration};

pub struct Session {
    pub record: Record,
    pub step: u16,
    pub playing: bool,
    clock: FixedStep,
}

fn switch(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

impl Session {
    pub fn new(case: Case, step: u16) -> Self {
        Self {
            record: Record::run(case),
            step,
            playing: false,
            clock: FixedStep::default(),
        }
    }

    pub fn name(&self) -> &'static str {
        match self.record.case {
            Case::Range(_) => "range",
            Case::Trip => "trip",
        }
    }

    pub fn sample(&self) -> &Sample {
        self.record.at(self.step)
    }

    pub fn replay(&self) -> String {
        let mut cmd = format!(
            "activity inspect --case {} --step {}",
            self.name(),
            self.step
        );
        if let Case::Range(i) = self.record.case {
            write!(
                cmd,
                " --player {},{} --full-radius {} --radius {} --pin {} --ready {}",
                i.player.x,
                i.player.z,
                i.full_radius,
                i.radius,
                switch(i.pin),
                switch(i.ready)
            )
            .unwrap();
        }
        cmd
    }

    pub fn report(&self) -> String {
        let sample = self.sample();
        let scope = &sample.scope;
        let i = scope.inputs;
        let mut text = format!(
            "replay: {}\nplayer=({},{}) full_radius={} update_radius={} pin_B={} ready_B={}\n\
             full_requests={} selected={} advanced_roots={}\n",
            self.replay(),
            i.player.x,
            i.player.z,
            i.full_radius,
            i.radius,
            i.pin,
            i.ready,
            scope.full.len(),
            scope.selected.len(),
            sample.machines.iter().filter(|m| m.advanced).count(),
        );
        for ((name, pos), m) in ROOTS.into_iter().zip(sample.machines) {
            let [sand, fuel, glass] = m.slots();
            writeln!(
                text,
                "{name} ({},{}) zone={:?} selected={} advanced={} ticks={} \
                sand={sand} fuel={fuel} glass={glass} cook={} burn={}",
                pos.x,
                pos.z,
                scope.zone(pos),
                scope.selected.contains(&pos),
                m.advanced,
                m.ticks,
                m.furnace.cook(),
                m.furnace.burn()
            )
            .unwrap();
        }
        text
    }

    pub fn key(&mut self, key: KeyCode, shift: bool) -> bool {
        use KeyCode::*;
        let distance = if shift { 20 } else { 1 };
        match key {
            Space => {
                if self.step == END {
                    self.step = START;
                    self.clock = FixedStep::default();
                }
                self.playing = !self.playing;
                return true;
            }
            KeyP => {
                println!("{}", self.replay());
                return false;
            }
            ArrowLeft => self.step = (self.step - distance).max(START),
            ArrowRight => self.step = (self.step + distance).min(END),
            Home => self.step = START,
            End => self.step = END,
            Tab => {
                self.record = Record::run(match self.record.case {
                    Case::Trip => Case::Range(Inputs::default()),
                    Case::Range(_) => Case::Trip,
                });
            }
            KeyR => *self = Self::new(Case::Range(Inputs::default()), START),
            _ => {
                let Case::Range(mut i) = self.record.case else {
                    return false;
                };
                match key {
                    KeyW => i.player.z = (i.player.z - 1).max(-8),
                    KeyS => i.player.z = (i.player.z + 1).min(8),
                    KeyA => i.player.x = (i.player.x - 1).max(-8),
                    KeyD => i.player.x = (i.player.x + 1).min(8),
                    KeyB => i.pin = !i.pin,
                    KeyM => i.ready = !i.ready,
                    BracketLeft => i.radius = i.radius.saturating_sub(1),
                    BracketRight => i.radius = (i.radius + 1).min(10),
                    Minus => i.full_radius = i.full_radius.saturating_sub(1),
                    Equal => i.full_radius = (i.full_radius + 1).min(10),
                    _ => return false,
                }
                *self = Self::new(Case::Range(i), self.step);
            }
        }
        self.playing = false;
        self.clock = FixedStep::default();
        true
    }

    pub fn play(&mut self, dt: Duration) -> bool {
        if !self.playing {
            return false;
        }
        let n = self.clock.advance(dt).min(u64::from(END - self.step));
        self.step += n as u16;
        self.playing = self.step < END;
        true
    }
}
