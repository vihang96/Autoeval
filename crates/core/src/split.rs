//! Train / val / test as a type — `docs/DESIGN.md` §8, invariant 6.
//!
//! A type rather than a convention because the optimizer must not see `test`, and a convention
//! is enforced by whoever remembers it. Landing it now, before the optimizer exists, is the
//! whole point: retrofitting means re-labelling data that has already been annotated.

use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Display, EnumString,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum Split {
    /// The optimizer proposes against this.
    Train,
    /// The optimizer selects against this.
    Val,
    /// Reported, never optimized against.
    ///
    /// Default so that someone who has never thought about splits cannot accidentally train on
    /// their only data — the failure that silently inflates every number afterwards.
    #[default]
    Test,
}

impl Split {
    /// Whether the optimizer may read samples in this split (`DESIGN.md` §8, invariant 6).
    pub fn is_visible_to_optimizer(self) -> bool {
        matches!(self, Self::Train | Self::Val)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unspecified_data_defaults_to_test() {
        assert_eq!(Split::default(), Split::Test);
    }

    #[test]
    fn the_optimizer_cannot_see_test() {
        assert!(Split::Train.is_visible_to_optimizer());
        assert!(Split::Val.is_visible_to_optimizer());
        assert!(!Split::Test.is_visible_to_optimizer());
    }

    #[test]
    fn round_trips_through_the_wire_names_used_in_jsonl() {
        for (s, name) in [
            (Split::Train, "\"train\""),
            (Split::Val, "\"val\""),
            (Split::Test, "\"test\""),
        ] {
            assert_eq!(serde_json::to_string(&s).unwrap(), name);
            assert_eq!(serde_json::from_str::<Split>(name).unwrap(), s);
        }
    }
}
