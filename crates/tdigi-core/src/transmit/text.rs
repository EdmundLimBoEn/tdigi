//! Working English placeholders for transmit status and errors. Tracked in docs/NEW-STRINGS.md.
//! Each value is also a distinct status identifier, so keep them unique.

pub const IDLE: &str = "Not transmitting";
pub const ARM_REQUIRED: &str = "Arm TX before sending.";
pub const HOTKEY_UNAVAILABLE: &str =
    "Transmit unavailable: the stop shortcut could not be registered.";
pub const RELEASE_UNCONFIRMED: &str = "PTT release not confirmed. Press Stop again.";
pub const AUDIO_STOP_UNCONFIRMED: &str = "Audio stop not confirmed. Transmit remains blocked.";
pub const TRANSMITTING: &str = "Transmitting";
pub const STOPPED: &str = "Stopped";
pub const BUSY: &str = "A transmission is already active.";
pub const NOT_ENABLED_OR_NO_CALL: &str = "Transmit is off or no callsign is set.";
pub const NO_OUTPUT: &str = "Choose a transmit audio output.";
pub const RECEIVER_UNAVAILABLE: &str = "Receiver unavailable. Start receiving and try again.";
pub const PTT_UNAVAILABLE: &str = "PTT unavailable. Check the PTT settings.";
pub const UNSUPPORTED_MODE: &str = "This mode cannot transmit.";
pub const INVALID_MESSAGE: &str = "This message cannot be sent in this mode.";
pub const SENDER_MISMATCH: &str = "The sending callsign must match My Call in Station Details.";
pub const NO_OBSERVATION: &str =
    "Wait for a live decode of this station on the current dial and mode.";
pub const CQ_ONLY: &str = "Only CQ can use a manual transmit period.";
pub const PREPARING: &str = "Preparing transmission";
pub const FAILED: &str = "Transmission failed.";
pub const SCHEDULED: &str = "Waiting for the next slot";
pub const COMPLETE: &str = "Transmission complete";
pub const BAND_UNAVAILABLE: &str = "Transmit is not allowed on this frequency.";
pub const INVALID_SETTINGS: &str =
    "Invalid transmit settings. Check level, offset, watchdog and device.";
pub const INVALID_PTT_ADDRESS: &str = "Invalid CAT address. Use a numeric IP and port.";
pub const INVALID_PTT_PORT: &str = "Invalid PTT serial port.";

const ALL: &[&str] = &[
    IDLE,
    ARM_REQUIRED,
    HOTKEY_UNAVAILABLE,
    RELEASE_UNCONFIRMED,
    AUDIO_STOP_UNCONFIRMED,
    TRANSMITTING,
    STOPPED,
    BUSY,
    NOT_ENABLED_OR_NO_CALL,
    NO_OUTPUT,
    RECEIVER_UNAVAILABLE,
    PTT_UNAVAILABLE,
    UNSUPPORTED_MODE,
    INVALID_MESSAGE,
    SENDER_MISMATCH,
    NO_OBSERVATION,
    CQ_ONLY,
    PREPARING,
    FAILED,
    SCHEDULED,
    COMPLETE,
    BAND_UNAVAILABLE,
    INVALID_SETTINGS,
    INVALID_PTT_ADDRESS,
    INVALID_PTT_PORT,
];

/// True when the text is one of the transmit messages above.
pub fn is_transmit_message(text: &str) -> bool {
    ALL.contains(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_distinct_identifiers() {
        for (index, text) in ALL.iter().enumerate() {
            assert!(!text.is_empty() && !text.contains("pending:"));
            assert!(!ALL[index + 1..].contains(text), "duplicate {text}");
        }
        assert!(is_transmit_message(STOPPED));
        assert!(!is_transmit_message("disk full"));
    }
}
