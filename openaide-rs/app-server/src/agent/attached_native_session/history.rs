/// Whether closing a Native Session could lose something only the open session holds.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::agent) enum SessionHistory {
    /// Created here and never prompted. An Agent that forgot it gets a replacement.
    Empty,
    /// Prompted, but no prompt ever succeeded, so nothing proves the Agent stored it.
    Unconfirmed,
    /// The Agent can restore it.
    Kept,
}

impl SessionHistory {
    /// A prompt or a load succeeded.
    pub(super) fn confirm(&mut self) {
        *self = Self::Kept;
    }

    pub(super) fn prompt_failed(&mut self) {
        if *self != Self::Kept {
            *self = Self::Unconfirmed;
        }
    }

    pub(super) fn may_be_released(self) -> bool {
        self != Self::Unconfirmed
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Unconfirmed => "unconfirmed",
            Self::Kept => "kept",
        }
    }
}
