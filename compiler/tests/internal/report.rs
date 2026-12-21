use super::{terminal_color, OsStr};

#[test]
fn interactive_color_is_available_on_an_xterm() {
    assert!(terminal_color(true, Some(OsStr::new("xterm-256color"))));
}

#[test]
fn dumb_terminals_get_readable_plain_text() {
    assert!(!terminal_color(true, Some(OsStr::new("dumb"))));
}

#[test]
fn a_redirected_xterm_stream_has_no_color_by_default() {
    assert!(!terminal_color(false, Some(OsStr::new("xterm-256color"))));
}
