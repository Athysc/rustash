//! Process exit codes shared by the CLI and documented for scripts (plan §4.4).

/// Outcome of a CLI invocation, mapped to a stable process exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExitCode {
    /// 0: all selected jobs succeeded (warnings and provider-disabled skips allowed).
    Ok,
    /// 1: completed, but some files or targets failed.
    Partial,
    /// 2: usage or config error (clap also uses 2).
    UsageOrConfig,
    /// 3: sign-in needed, or the vault is locked.
    SignInNeeded,
    /// 4: another run holds the lock for a requested source.
    Locked,
    /// 5: safety guard (deletion limit not confirmed, or source root missing/empty).
    SafetyGuard,
    /// 6: nothing could run; every selected target was unavailable.
    NothingRan,
    /// 130: interrupted (Ctrl-C).
    Interrupted,
}

impl ExitCode {
    /// Numeric process exit code.
    pub fn code(self) -> u8 {
        match self {
            Self::Ok => 0,
            Self::Partial => 1,
            Self::UsageOrConfig => 2,
            Self::SignInNeeded => 3,
            Self::Locked => 4,
            Self::SafetyGuard => 5,
            Self::NothingRan => 6,
            Self::Interrupted => 130,
        }
    }

    /// Priority when several outcomes apply: 2 > 3 > 5 > 1 > 4 > 6 > 0 (§4.4).
    /// Interruption overrides everything else.
    fn priority(self) -> u8 {
        match self {
            Self::Interrupted => 8,
            Self::UsageOrConfig => 7,
            Self::SignInNeeded => 6,
            Self::SafetyGuard => 5,
            Self::Partial => 4,
            Self::Locked => 3,
            Self::NothingRan => 2,
            Self::Ok => 1,
        }
    }

    /// Combine two outcomes, keeping the higher-priority one.
    pub fn combine(self, other: Self) -> Self {
        if other.priority() > self.priority() {
            other
        } else {
            self
        }
    }

    /// Combine many outcomes; an empty set is `Ok`.
    pub fn combine_all(codes: impl IntoIterator<Item = Self>) -> Self {
        codes.into_iter().fold(Self::Ok, Self::combine)
    }
}

impl From<ExitCode> for std::process::ExitCode {
    fn from(code: ExitCode) -> Self {
        std::process::ExitCode::from(code.code())
    }
}

#[cfg(test)]
mod tests {
    use super::ExitCode::*;
    use super::*;

    #[test]
    fn codes_match_plan_table() {
        let got: Vec<u8> = [
            Ok,
            Partial,
            UsageOrConfig,
            SignInNeeded,
            Locked,
            SafetyGuard,
            NothingRan,
            Interrupted,
        ]
        .iter()
        .map(|c| c.code())
        .collect();
        assert_eq!(got, [0, 1, 2, 3, 4, 5, 6, 130]);
    }

    #[test]
    fn priority_order_is_2_3_5_1_4_6_0() {
        let order = [
            UsageOrConfig,
            SignInNeeded,
            SafetyGuard,
            Partial,
            Locked,
            NothingRan,
            Ok,
        ];
        for (i, hi) in order.iter().enumerate() {
            for lo in &order[i + 1..] {
                assert_eq!(hi.combine(*lo), *hi, "{hi:?} should beat {lo:?}");
                assert_eq!(lo.combine(*hi), *hi, "{hi:?} should beat {lo:?}");
            }
        }
        assert_eq!(ExitCode::combine_all([]), Ok);
        assert_eq!(ExitCode::combine_all([Partial, Locked, SafetyGuard]), SafetyGuard);
        assert_eq!(Interrupted.combine(UsageOrConfig), Interrupted);
    }
}
