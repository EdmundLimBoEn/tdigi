use std::{
    fmt,
    io::{self, Write},
};
use tdigi_core::{Cancel, Result};

// A closed diagnostics pipe must not abort capture or hide a valid decode.
macro_rules! diagnostic {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr().lock(), $($arg)*);
    }};
}
pub(super) use diagnostic;

pub(super) struct DecodeOutput<'a> {
    cancel: &'a Cancel,
    error: Option<io::Error>,
}

impl<'a> DecodeOutput<'a> {
    pub(super) fn new(cancel: &'a Cancel) -> Self {
        Self {
            cancel,
            error: None,
        }
    }

    pub(super) fn line(&mut self, line: fmt::Arguments<'_>) {
        // A session can deliver queued records after cancellation.
        if self.error.is_none()
            && let Err(error) = writeln!(io::stdout().lock(), "{line}")
        {
            self.error = Some(error);
            self.cancel.cancel();
        }
    }

    pub(super) fn finish<T>(self, result: Result<T>) -> Result<T> {
        if let Some(error) = self.error
            && error.kind() != io::ErrorKind::BrokenPipe
        {
            return Err(format!("Could not write decoded output: {error}").into());
        }
        result
    }
}
