#![cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]

use super::binding::{matches_binding, same_binding, Binding, KeyEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    pub hold_threshold_ms: u64,
    pub double_tap_window_ms: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            hold_threshold_ms: 300,
            double_tap_window_ms: 400,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationCommand {
    StartHold,
    ArmDoubleTap,
    CancelShortPress,
    CommitHold,
    StartHandsFree,
    StopHandsFree,
    ToggleOn,
    ToggleOff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Holding { down_ms: u64 },
    Arming { up_ms: u64 },
    HandsFree,
    ToggleSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyInput {
    GlobalDown { time_ms: u64 },
    GlobalUp { time_ms: u64 },
    ToggleDown { time_ms: u64 },
    ToggleUp { time_ms: u64 },
    Tick { time_ms: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    timing: Timing,
    phase: Phase,
}

impl Machine {
    pub fn new(timing: Timing) -> Self {
        Self {
            timing,
            phase: Phase::Idle,
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn set_timing(&mut self, timing: Timing) {
        self.timing = timing;
    }

    /// Stop the current gesture and return to idle, including after an error.
    pub fn force_idle(&mut self) -> Vec<DictationCommand> {
        let commands = match self.phase {
            Phase::Idle => Vec::new(),
            Phase::Holding { .. } | Phase::Arming { .. } => {
                vec![DictationCommand::CancelShortPress]
            }
            Phase::HandsFree => vec![DictationCommand::StopHandsFree],
            Phase::ToggleSession => vec![DictationCommand::ToggleOff],
        };
        self.phase = Phase::Idle;
        commands
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn deadline_ms(&self) -> Option<u64> {
        match self.phase {
            Phase::Arming { up_ms } => {
                Some(up_ms.saturating_add(self.timing.double_tap_window_ms).saturating_add(1))
            }
            Phase::Idle | Phase::Holding { .. } | Phase::HandsFree | Phase::ToggleSession => None,
        }
    }

    pub fn handle(&mut self, input: HotkeyInput) -> Vec<DictationCommand> {
        match input {
            HotkeyInput::Tick { time_ms } => self.on_tick(time_ms),
            HotkeyInput::GlobalDown { time_ms } => self.on_global_down(time_ms),
            HotkeyInput::GlobalUp { time_ms } => self.on_global_up(time_ms),
            HotkeyInput::ToggleDown { time_ms } => self.on_toggle_down(time_ms),
            HotkeyInput::ToggleUp { .. } => Vec::new(),
        }
    }

    fn on_tick(&mut self, time_ms: u64) -> Vec<DictationCommand> {
        match self.phase {
            Phase::Arming { up_ms } if time_ms.saturating_sub(up_ms) > self.timing.double_tap_window_ms => {
                self.phase = Phase::Idle;
                vec![DictationCommand::CancelShortPress]
            }
            Phase::Idle
            | Phase::Holding { .. }
            | Phase::Arming { .. }
            | Phase::HandsFree
            | Phase::ToggleSession => Vec::new(),
        }
    }

    fn on_global_down(&mut self, time_ms: u64) -> Vec<DictationCommand> {
        match self.phase {
            Phase::Idle => {
                self.phase = Phase::Holding { down_ms: time_ms };
                vec![DictationCommand::StartHold]
            }
            Phase::Holding { .. } => Vec::new(),
            Phase::Arming { up_ms } => {
                let delta = time_ms.saturating_sub(up_ms);
                if delta <= self.timing.double_tap_window_ms {
                    self.phase = Phase::HandsFree;
                    vec![DictationCommand::StartHandsFree]
                } else {
                    self.phase = Phase::Holding { down_ms: time_ms };
                    vec![DictationCommand::CancelShortPress, DictationCommand::StartHold]
                }
            }
            Phase::HandsFree => {
                self.phase = Phase::Idle;
                vec![DictationCommand::StopHandsFree]
            }
            Phase::ToggleSession => {
                self.phase = Phase::Holding { down_ms: time_ms };
                vec![DictationCommand::ToggleOff, DictationCommand::StartHold]
            }
        }
    }

    fn on_global_up(&mut self, time_ms: u64) -> Vec<DictationCommand> {
        match self.phase {
            Phase::Holding { down_ms } => {
                let held = time_ms.saturating_sub(down_ms);
                if held >= self.timing.hold_threshold_ms {
                    self.phase = Phase::Idle;
                    vec![DictationCommand::CommitHold]
                } else {
                    self.phase = Phase::Arming { up_ms: time_ms };
                    vec![DictationCommand::ArmDoubleTap]
                }
            }
            Phase::Idle | Phase::Arming { .. } | Phase::HandsFree | Phase::ToggleSession => Vec::new(),
        }
    }

    fn on_toggle_down(&mut self, time_ms: u64) -> Vec<DictationCommand> {
        match self.phase {
            Phase::Idle => {
                self.phase = Phase::ToggleSession;
                vec![DictationCommand::ToggleOn]
            }
            Phase::ToggleSession => {
                self.phase = Phase::Idle;
                vec![DictationCommand::ToggleOff]
            }
            Phase::HandsFree => {
                self.phase = Phase::Idle;
                vec![DictationCommand::StopHandsFree]
            }
            Phase::Arming { .. } => {
                self.phase = Phase::Idle;
                vec![DictationCommand::CancelShortPress]
            }
            Phase::Holding { down_ms } => {
                let held = time_ms.saturating_sub(down_ms);
                self.phase = Phase::Idle;
                if held >= self.timing.hold_threshold_ms {
                    vec![DictationCommand::CommitHold]
                } else {
                    vec![DictationCommand::CancelShortPress]
                }
            }
        }
    }
}

pub fn classify(global: &Binding, single: Option<&Binding>, event: &KeyEvent) -> Option<HotkeyInput> {
    if event.repeat || !matches_binding(global, single, event) {
        return None;
    }
    let global_hit = same_binding(global, event);
    if global_hit {
        return Some(if event.down {
            HotkeyInput::GlobalDown { time_ms: event.time_ms }
        } else {
            HotkeyInput::GlobalUp { time_ms: event.time_ms }
        });
    }
    Some(if event.down {
        HotkeyInput::ToggleDown { time_ms: event.time_ms }
    } else {
        HotkeyInput::ToggleUp { time_ms: event.time_ms }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkey::binding::{Binding, KeyEvent, Mods, VK_F17, VK_V};

    fn timing() -> Timing {
        Timing {
            hold_threshold_ms: 300,
            double_tap_window_ms: 400,
        }
    }

    fn down(t: u64) -> HotkeyInput {
        HotkeyInput::GlobalDown { time_ms: t }
    }
    fn up(t: u64) -> HotkeyInput {
        HotkeyInput::GlobalUp { time_ms: t }
    }
    fn tick(t: u64) -> HotkeyInput {
        HotkeyInput::Tick { time_ms: t }
    }
    fn toggle(t: u64) -> HotkeyInput {
        HotkeyInput::ToggleDown { time_ms: t }
    }

    #[test]
    fn repeated_holds_and_errors_return_to_idle() {
        let mut machine = Machine::new(timing());
        for start in [0_u64, 1_000, 2_000, 3_000] {
            assert_eq!(machine.handle(down(start)), vec![DictationCommand::StartHold]);
            assert_eq!(
                machine.handle(up(start + 400)),
                vec![DictationCommand::CommitHold]
            );
            assert_eq!(machine.phase(), Phase::Idle);
        }
        machine.handle(down(5_000));
        machine.handle(toggle(5_100));
        assert_eq!(machine.phase(), Phase::Idle);
        machine.handle(down(5_050));
        assert_eq!(machine.force_idle(), vec![DictationCommand::CancelShortPress]);
        assert_eq!(machine.phase(), Phase::Idle);
        assert_eq!(machine.handle(down(5_200)), vec![DictationCommand::StartHold]);
        assert_eq!(machine.handle(up(5_600)), vec![DictationCommand::CommitHold]);
        assert_eq!(machine.phase(), Phase::Idle);
    }

    #[test]
    fn hold_commits_at_and_above_threshold() {
        let mut machine = Machine::new(timing());
        assert_eq!(machine.handle(down(0)), vec![DictationCommand::StartHold]);
        assert_eq!(machine.phase(), Phase::Holding { down_ms: 0 });
        assert_eq!(machine.handle(down(50)), Vec::<DictationCommand>::new());
        assert_eq!(machine.handle(up(300)), vec![DictationCommand::CommitHold]);
        assert_eq!(machine.phase(), Phase::Idle);

        let mut machine = Machine::new(timing());
        machine.handle(down(0));
        assert_eq!(machine.handle(up(800)), vec![DictationCommand::CommitHold]);
    }

    #[test]
    fn short_tap_arms_then_cancels_when_no_second_tap() {
        let mut machine = Machine::new(timing());
        machine.handle(down(0));
        assert_eq!(machine.handle(up(299)), vec![DictationCommand::ArmDoubleTap]);
        assert_eq!(machine.phase(), Phase::Arming { up_ms: 299 });
        assert_eq!(machine.deadline_ms(), Some(299 + 400 + 1));
        assert_eq!(machine.handle(tick(699)), Vec::<DictationCommand>::new());
        assert_eq!(machine.handle(tick(700)), vec![DictationCommand::CancelShortPress]);
        assert_eq!(machine.phase(), Phase::Idle);
        assert_eq!(machine.deadline_ms(), None);
    }

    #[test]
    fn double_tap_enters_hands_free_and_later_tap_stops() {
        let mut machine = Machine::new(timing());
        assert_eq!(machine.handle(down(0)), vec![DictationCommand::StartHold]);
        assert_eq!(machine.handle(up(100)), vec![DictationCommand::ArmDoubleTap]);
        assert_eq!(machine.handle(down(200)), vec![DictationCommand::StartHandsFree]);
        assert_eq!(machine.phase(), Phase::HandsFree);
        assert_eq!(machine.handle(up(250)), Vec::<DictationCommand>::new());
        assert_eq!(machine.phase(), Phase::HandsFree);
        assert_eq!(machine.handle(down(1000)), vec![DictationCommand::StopHandsFree]);
        assert_eq!(machine.handle(up(1100)), Vec::<DictationCommand>::new());
        assert_eq!(machine.phase(), Phase::Idle);
        assert_eq!(machine.handle(down(1200)), vec![DictationCommand::StartHold]);
    }

    #[test]
    fn second_tap_on_the_window_edge_still_counts() {
        let mut machine = Machine::new(timing());
        machine.handle(down(0));
        machine.handle(up(100));
        assert_eq!(machine.handle(down(500)), vec![DictationCommand::StartHandsFree]);
    }

    #[test]
    fn late_second_press_cancels_then_starts_a_new_hold() {
        let mut machine = Machine::new(timing());
        machine.handle(down(0));
        machine.handle(up(100));
        assert_eq!(
            machine.handle(down(501)),
            vec![DictationCommand::CancelShortPress, DictationCommand::StartHold]
        );
        assert_eq!(machine.phase(), Phase::Holding { down_ms: 501 });
    }

    #[test]
    fn single_tap_toggle_ignores_key_up() {
        let mut machine = Machine::new(timing());
        assert_eq!(machine.handle(toggle(0)), vec![DictationCommand::ToggleOn]);
        assert_eq!(
            machine.handle(HotkeyInput::ToggleUp { time_ms: 40 }),
            Vec::<DictationCommand>::new()
        );
        assert_eq!(machine.phase(), Phase::ToggleSession);
        assert_eq!(machine.handle(toggle(500)), vec![DictationCommand::ToggleOff]);
        assert_eq!(machine.phase(), Phase::Idle);
    }

    #[test]
    fn toggle_stops_hands_free_without_starting_again() {
        let mut machine = Machine::new(timing());
        machine.handle(down(0));
        machine.handle(up(40));
        machine.handle(down(80));
        assert_eq!(machine.handle(toggle(900)), vec![DictationCommand::StopHandsFree]);
        assert_eq!(machine.phase(), Phase::Idle);
    }

    #[test]
    fn global_key_ends_toggle_and_starts_hold() {
        let mut machine = Machine::new(timing());
        machine.handle(toggle(0));
        assert_eq!(
            machine.handle(down(200)),
            vec![DictationCommand::ToggleOff, DictationCommand::StartHold]
        );
        assert_eq!(machine.phase(), Phase::Holding { down_ms: 200 });
    }

    #[test]
    fn stray_key_ups_are_ignored() {
        let mut machine = Machine::new(timing());
        assert_eq!(machine.handle(up(10)), Vec::<DictationCommand>::new());
        machine.handle(toggle(0));
        assert_eq!(machine.handle(up(20)), Vec::<DictationCommand>::new());
    }

    #[test]
    fn classify_f17_and_ctrl_alt_v_and_ignores_repeats() {
        let global = Binding::f17();
        let single = Binding::ctrl_alt_v();
        let f17 = KeyEvent {
            vk: VK_F17,
            down: true,
            repeat: false,
            mods: Mods::default(),
            time_ms: 5,
        };
        assert_eq!(
            classify(&global, Some(&single), &f17),
            Some(HotkeyInput::GlobalDown { time_ms: 5 })
        );
        let repeat = KeyEvent { repeat: true, ..f17 };
        assert_eq!(classify(&global, Some(&single), &repeat), None);
        assert!(matches_binding(&global, Some(&single), &repeat));

        let chord = KeyEvent {
            vk: VK_V,
            down: true,
            repeat: false,
            mods: Mods {
                ctrl: true,
                alt: true,
                shift: false,
                win: false,
            },
            time_ms: 9,
        };
        assert_eq!(
            classify(&global, Some(&single), &chord),
            Some(HotkeyInput::ToggleDown { time_ms: 9 })
        );
        let up = KeyEvent { down: false, ..chord };
        assert_eq!(
            classify(&global, Some(&single), &up),
            Some(HotkeyInput::ToggleUp { time_ms: 9 })
        );
    }
}
