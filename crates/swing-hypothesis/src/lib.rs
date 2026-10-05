use rust_decimal::Decimal;
use swing_structure::{BreakKind, Direction, StructureBreak};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupState {
    AwaitContextDestination,
    AwaitPathAlignment,
    PathAdvancing,
    PathPullbackActive,
    TriggerCountertrendActive,
    TriggerChochSeen,
    TriggerBosOneSeen,
    TriggerBosTwoSeen,
    AwaitTriggerRetest,
    EntryEligible,
    Entered,
    PathResumed,
    DestinationReached,
    Invalidated,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerRule {
    Choch,
    ChochFirstBos,
    ChochSecondBos,
    SecondBosRetest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupConfig {
    pub trigger_rule: TriggerRule,
    pub max_age_ns: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryIntent {
    pub setup_id: u64,
    pub direction: Direction,
    pub created_at_ns: i64,
    pub stop: Decimal,
    pub target: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition {
    pub setup_id: u64,
    pub at_ns: i64,
    pub from: SetupState,
    pub to: SetupState,
    pub reason: &'static str,
}

pub struct NestedSetup {
    id: u64,
    direction: Direction,
    state: SetupState,
    created_at_ns: i64,
    config: SetupConfig,
    destination: Option<Decimal>,
    invalidation: Option<Decimal>,
    trigger_bos_count: u8,
    transitions: Vec<Transition>,
}

impl NestedSetup {
    pub fn new(id: u64, direction: Direction, created_at_ns: i64, config: SetupConfig) -> Self {
        assert!(direction != Direction::Neutral);
        assert!(config.max_age_ns > 0);
        Self {
            id,
            direction,
            state: SetupState::AwaitContextDestination,
            created_at_ns,
            config,
            destination: None,
            invalidation: None,
            trigger_bos_count: 0,
            transitions: Vec::new(),
        }
    }

    pub fn state(&self) -> SetupState {
        self.state
    }
    pub fn transitions(&self) -> &[Transition] {
        &self.transitions
    }

    pub fn set_context(&mut self, at_ns: i64, destination: Decimal, invalidation: Decimal) {
        if self.state != SetupState::AwaitContextDestination {
            return;
        }
        self.destination = Some(destination);
        self.invalidation = Some(invalidation);
        self.move_to(
            at_ns,
            SetupState::AwaitPathAlignment,
            "context destination selected",
        );
    }

    pub fn set_path_aligned(&mut self, at_ns: i64) {
        if self.state == SetupState::AwaitPathAlignment {
            self.move_to(
                at_ns,
                SetupState::PathAdvancing,
                "path aligned with context",
            );
        }
    }

    pub fn start_path_pullback(&mut self, at_ns: i64) {
        if self.state == SetupState::PathAdvancing {
            self.move_to(
                at_ns,
                SetupState::PathPullbackActive,
                "path pullback started",
            );
            self.move_to(
                at_ns,
                SetupState::TriggerCountertrendActive,
                "trigger countertrend active",
            );
        }
    }

    pub fn on_trigger_break(&mut self, event: &StructureBreak) -> Option<EntryIntent> {
        if self.terminal() || event.direction != self.direction {
            return None;
        }
        match (self.state, event.kind) {
            (SetupState::TriggerCountertrendActive, BreakKind::Choch) => {
                self.move_to(
                    event.event_time_ns,
                    SetupState::TriggerChochSeen,
                    "trigger CHoCH",
                );
                if self.config.trigger_rule == TriggerRule::Choch {
                    return self.make_eligible(event.event_time_ns);
                }
            }
            (SetupState::TriggerChochSeen, BreakKind::Bos) => {
                self.trigger_bos_count = 1;
                self.move_to(
                    event.event_time_ns,
                    SetupState::TriggerBosOneSeen,
                    "first trigger BOS",
                );
                if self.config.trigger_rule == TriggerRule::ChochFirstBos {
                    return self.make_eligible(event.event_time_ns);
                }
            }
            (SetupState::TriggerBosOneSeen, BreakKind::Bos) => {
                self.trigger_bos_count = 2;
                self.move_to(
                    event.event_time_ns,
                    SetupState::TriggerBosTwoSeen,
                    "second trigger BOS",
                );
                if self.config.trigger_rule == TriggerRule::ChochSecondBos {
                    return self.make_eligible(event.event_time_ns);
                }
                if self.config.trigger_rule == TriggerRule::SecondBosRetest {
                    self.move_to(
                        event.event_time_ns,
                        SetupState::AwaitTriggerRetest,
                        "await trigger retest",
                    );
                }
            }
            _ => {}
        }
        None
    }

    pub fn on_trigger_retest(&mut self, at_ns: i64) -> Option<EntryIntent> {
        if self.state == SetupState::AwaitTriggerRetest {
            return self.make_eligible(at_ns);
        }
        None
    }

    pub fn mark_entered(&mut self, at_ns: i64) {
        if self.state == SetupState::EntryEligible {
            self.move_to(at_ns, SetupState::Entered, "simulated entry filled");
        }
    }

    pub fn observe_price(&mut self, at_ns: i64, price: Decimal) {
        if self.terminal() {
            return;
        }
        if at_ns - self.created_at_ns > self.config.max_age_ns {
            self.move_to(at_ns, SetupState::Expired, "setup age exceeded");
            return;
        }
        if let Some(level) = self.invalidation {
            let invalid = match self.direction {
                Direction::Bullish => price <= level,
                Direction::Bearish => price >= level,
                Direction::Neutral => true,
            };
            if invalid {
                self.move_to(
                    at_ns,
                    SetupState::Invalidated,
                    "context invalidation reached",
                );
                return;
            }
        }
        if let Some(level) = self.destination {
            let reached = match self.direction {
                Direction::Bullish => price >= level,
                Direction::Bearish => price <= level,
                Direction::Neutral => false,
            };
            if reached {
                self.move_to(
                    at_ns,
                    SetupState::DestinationReached,
                    "context destination reached",
                );
            }
        }
    }

    fn make_eligible(&mut self, at_ns: i64) -> Option<EntryIntent> {
        let stop = self.invalidation?;
        let target = self.destination?;
        self.move_to(at_ns, SetupState::EntryEligible, "trigger rule completed");
        Some(EntryIntent {
            setup_id: self.id,
            direction: self.direction,
            created_at_ns: at_ns,
            stop,
            target,
        })
    }

    fn terminal(&self) -> bool {
        matches!(
            self.state,
            SetupState::DestinationReached | SetupState::Invalidated | SetupState::Expired
        )
    }

    fn move_to(&mut self, at_ns: i64, to: SetupState, reason: &'static str) {
        let from = self.state;
        self.state = to;
        self.transitions.push(Transition {
            setup_id: self.id,
            at_ns,
            from,
            to,
            reason,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swing_structure::BreakRule;

    fn change(kind: BreakKind, direction: Direction, at: i64) -> StructureBreak {
        StructureBreak {
            kind,
            direction,
            event_time_ns: at,
            reference_origin_time_ns: 1,
            reference_confirmed_time_ns: 2,
            reference_price: Decimal::new(10, 0),
            break_price: Decimal::new(11, 0),
            rule: BreakRule::CloseBeyond,
        }
    }

    fn configured(rule: TriggerRule) -> NestedSetup {
        let mut setup = NestedSetup::new(
            7,
            Direction::Bullish,
            0,
            SetupConfig {
                trigger_rule: rule,
                max_age_ns: 100,
            },
        );
        setup.set_context(1, Decimal::new(20, 0), Decimal::new(5, 0));
        setup.set_path_aligned(2);
        setup.start_path_pullback(3);
        setup
    }

    #[test]
    fn second_bos_retest_completes_nested_trigger() {
        let mut setup = configured(TriggerRule::SecondBosRetest);
        assert!(
            setup
                .on_trigger_break(&change(BreakKind::Choch, Direction::Bullish, 4))
                .is_none()
        );
        assert!(
            setup
                .on_trigger_break(&change(BreakKind::Bos, Direction::Bullish, 5))
                .is_none()
        );
        assert!(
            setup
                .on_trigger_break(&change(BreakKind::Bos, Direction::Bullish, 6))
                .is_none()
        );
        assert_eq!(setup.state(), SetupState::AwaitTriggerRetest);
        let intent = setup.on_trigger_retest(7).expect("entry intent");
        assert_eq!(intent.stop, Decimal::new(5, 0));
        assert_eq!(intent.target, Decimal::new(20, 0));
    }

    #[test]
    fn opposite_trigger_events_do_not_promote_setup() {
        let mut setup = configured(TriggerRule::Choch);
        assert!(
            setup
                .on_trigger_break(&change(BreakKind::Choch, Direction::Bearish, 4))
                .is_none()
        );
        assert_eq!(setup.state(), SetupState::TriggerCountertrendActive);
    }

    #[test]
    fn setup_expires_causally() {
        let mut setup = configured(TriggerRule::Choch);
        setup.observe_price(101, Decimal::new(10, 0));
        assert_eq!(setup.state(), SetupState::Expired);
    }
}
