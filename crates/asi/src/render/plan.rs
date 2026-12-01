//! What the accelerated path is allowed to do, given what was observed.
//!
//! Every step that can fail - the configuration switch, the executable guard,
//! observing the renderer plug-in, resolving its dispatch table, capturing the
//! device - is reduced to one input here. The decision is a pure function of
//! those inputs so each refusal can be exercised on its own, and so the log
//! always names the first thing that was missing.

/// What the caller observed before asking for a decision.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Evidence {
    /// `Acceleration = 1` in the configuration.
    pub enabled: bool,
    /// The executable guard accepted the running image.
    pub executable_verified: bool,
    /// The renderer plug-in was observed loading and its handle is known.
    pub driver_observed: bool,
    /// `THRASH_opendll` resolved every export the engine asks for.
    pub table_resolved: bool,
    /// The dispatch table reproduces the plug-in's exports.
    pub table_patchable: bool,
    /// The device, immediate context and swap chain were captured.
    pub device_ready: bool,
}

/// The mode the accelerated path runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Our own pipeline draws the selected page.
    Accelerated,
    /// The plug-in keeps drawing everything; the loader's other work is unaffected.
    Compatibility(&'static str),
    /// Acceleration is switched off by configuration.
    Disabled(&'static str),
}

impl Mode {
    /// One log line describing the mode and, when it is not accelerated, why.
    #[must_use]
    pub fn describe(self) -> String {
        match self {
            Self::Accelerated => "acceleration active".to_owned(),
            Self::Compatibility(reason) => {
                format!("acceleration unavailable, compatibility mode: {reason}")
            }
            Self::Disabled(reason) => format!("acceleration disabled: {reason}"),
        }
    }
}

/// Decides the mode.
///
/// The checks run in the order they become knowable, so the reported reason is
/// the first missing piece rather than a later symptom of it.
#[must_use]
pub fn decide(evidence: &Evidence) -> Mode {
    if !evidence.enabled {
        return Mode::Disabled("switched off in the configuration");
    }
    if !evidence.executable_verified {
        return Mode::Compatibility("the executable guard did not accept this image");
    }
    if !evidence.driver_observed {
        return Mode::Compatibility("the renderer plug-in was not observed loading");
    }
    if !evidence.table_resolved {
        return Mode::Compatibility("the plug-in dispatch table was not filled");
    }
    if !evidence.table_patchable {
        return Mode::Compatibility("the dispatch table does not reproduce the plug-in's exports");
    }
    if !evidence.device_ready {
        return Mode::Compatibility("the device could not be captured");
    }
    Mode::Accelerated
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> Evidence {
        Evidence {
            enabled: true,
            executable_verified: true,
            driver_observed: true,
            table_resolved: true,
            table_patchable: true,
            device_ready: true,
        }
    }

    #[test]
    fn everything_observed_accelerates() {
        let mode = decide(&ready());
        assert_eq!(mode, Mode::Accelerated);
        assert_eq!(mode.describe(), "acceleration active");
    }

    #[test]
    fn switching_it_off_is_not_a_failure() {
        let mode = decide(&Evidence {
            enabled: false,
            ..ready()
        });
        assert_eq!(mode, Mode::Disabled("switched off in the configuration"));
        assert_ne!(mode, Mode::Accelerated);
        assert!(mode.describe().contains("disabled"));
    }

    #[test]
    fn each_missing_observation_degrades_in_order() {
        let cases: [(Evidence, &str); 5] = [
            (
                Evidence {
                    executable_verified: false,
                    ..ready()
                },
                "executable guard",
            ),
            (
                Evidence {
                    driver_observed: false,
                    ..ready()
                },
                "renderer plug-in",
            ),
            (
                Evidence {
                    table_resolved: false,
                    ..ready()
                },
                "dispatch table",
            ),
            (
                Evidence {
                    table_patchable: false,
                    ..ready()
                },
                "exports",
            ),
            (
                Evidence {
                    device_ready: false,
                    ..ready()
                },
                "device",
            ),
        ];
        for (evidence, expected) in cases {
            let mode = decide(&evidence);
            assert_ne!(mode, Mode::Accelerated, "{expected}");
            match mode {
                Mode::Compatibility(reason) => {
                    assert!(reason.contains(expected), "'{reason}' names '{expected}'");
                    assert!(mode.describe().starts_with("acceleration unavailable"));
                }
                other => panic!("expected compatibility mode, got {other:?}"),
            }
        }
    }

    #[test]
    fn the_first_missing_piece_is_the_reported_reason() {
        let mode = decide(&Evidence::default());
        assert_eq!(
            mode,
            Mode::Disabled("switched off in the configuration"),
            "an untouched configuration reports the switch, not a later step"
        );
    }

    #[test]
    fn nothing_observed_apart_from_the_guard_still_degrades() {
        let mode = decide(&Evidence {
            enabled: true,
            executable_verified: true,
            ..Evidence::default()
        });
        assert_eq!(
            mode,
            Mode::Compatibility("the renderer plug-in was not observed loading")
        );
    }
}
