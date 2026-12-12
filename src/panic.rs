//! A panic never reaches the user as a crash. Every panic is written to the
//! log with the place it came from, and a step that panics is reported as
//! failed instead of taking the program down.

use std::any::Any;
use std::panic::{AssertUnwindSafe, Location};
use std::sync::Arc;

use crate::error::{Error, Result};
use crate::model::log::Log;

/// Write every panic to the log, with its place, as 1.1.0 does.
pub fn report_to(log: Arc<Log>) {
    std::panic::set_hook(Box::new(move |info| {
        log.write(&panic_text(info.location(), info.payload()))
    }));
}

/// The line a panic becomes: `panic at file:line:column: message`.
fn panic_text(place: Option<&Location<'_>>, payload: &(dyn Any + Send)) -> String {
    let place = place.map_or_else(
        || String::from("unknown location"),
        |place| format!("{}:{}:{}", place.file(), place.line(), place.column()),
    );
    let payload = if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        String::from("unknown panic")
    };
    format!("panic at {place}: {payload}")
}

/// Run a step. A panic inside it comes back as a failure that says what
/// and where, and the rest of the program goes on.
#[track_caller]
pub fn caught<T>(step: impl FnOnce() -> T) -> Result<T> {
    let caller = Location::caller();
    std::panic::catch_unwind(AssertUnwindSafe(step)).map_err(|escaped| {
        let what = panic_text(None, &*escaped);
        Error::internal(format!(
            "a step failed unexpectedly at {}:{}:{}: {}",
            caller.file(),
            caller.line(),
            caller.column(),
            what.strip_prefix("panic at unknown location: ")
                .unwrap_or(&what)
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_that_panics_comes_back_as_a_failure() {
        let result = caught(|| -> i32 { panic!("the unavoidable happened") });
        let error = result.expect_err("a failure");
        assert_eq!(error.kind, crate::error::Kind::Internal);
        assert!(
            error.to_string().contains("the unavoidable happened"),
            "{}",
            error
        );
        assert!(
            error.to_string().contains("panic.rs"),
            "it says where it was called: {}",
            error
        );
    }

    #[test]
    fn a_step_that_works_gives_what_it_made() {
        assert_eq!(caught(|| String::from("fine")).unwrap(), "fine");
    }

    #[test]
    fn a_panic_is_one_line_with_its_place_and_its_message() {
        let line = panic_text(Some(Location::caller()), &"from the test");
        assert!(
            line.starts_with("panic at src\\panic.rs:")
                || line.starts_with("panic at src/panic.rs:"),
            "{line}"
        );
        assert!(line.ends_with(": from the test"), "{line}");
        assert_eq!(
            panic_text(None, &String::from("owned")),
            "panic at unknown location: owned"
        );
        #[derive(Debug)]
        struct Odd;
        assert_eq!(
            panic_text(None, &Odd),
            "panic at unknown location: unknown panic"
        );
    }
}
